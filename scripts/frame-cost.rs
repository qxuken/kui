//! Paired build and replay times in microseconds, editor access times in nanoseconds.

use kui_core::{Color, Core, Keyframe, NodeSpec, Size, Transition, WindowEvents};

fn size() -> Size {
    Size::new(600., 400.)
}

fn build(c: &mut Core, t: f64, n: u64, stride: u64) {
    c.set_time(t);
    let mut ui = c.frame(size(), 1.);
    ui.window_events(WindowEvents::default().on_focus("focus"));
    ui.configure_root(NodeSpec::column().fill());
    ui.leaf_keyed(
        "pulse",
        NodeSpec::column()
            .size(20., 20.)
            .bg(Color::hex(0x000000ff))
            .transition_with(Transition::ms(1000.))
            .keyframes(vec![Keyframe::default().at(0.5).bg(Color::hex(0xffffffff))]),
    );
    for i in 0..n {
        let mut spec = NodeSpec::column().size(1., 1.);
        if stride > 0 && i % stride == 0 {
            spec = spec.transition_with(Transition::ms(1000.));
        }
        ui.leaf_indexed(i, spec);
    }
    ui.finish();
}

fn warm(n: u64, stride: u64) -> Core {
    let mut c = Core::new();
    build(&mut c, 0., n, stride);
    assert!(!c.reframe(size(), 1.));
    build(&mut c, 0.05, n, stride);
    c
}

fn main() {
    for stride in [0, 100, 1] {
        for n in [100, 1000, 2000, 5000, 10000] {
            let (mut a, mut b) = (warm(n, stride), warm(n, stride));
            let mut samples = [vec![], vec![]];
            for f in 1..=35 {
                let t = 0.05 + f as f64 * 0.01;
                for j in [f % 2, 1 - f % 2] {
                    let start = std::time::Instant::now();
                    if j == 0 {
                        build(&mut a, t, n, stride);
                    } else {
                        b.set_time(t);
                        assert!(b.reframe(size(), 1.));
                    }
                    samples[j].push(start.elapsed().as_micros());
                }
            }
            // Check the final paired output outside the timed region.
            let (full, replay) = (a.drawn().0, b.drawn().0);
            assert_eq!(full.clips, replay.clips);
            assert_eq!(full.quads.len(), replay.quads.len());
            for (x, y) in full.quads.iter().zip(&replay.quads) {
                assert_eq!(
                    (x.kind, x.rect, x.color, x.clip),
                    (y.kind, y.rect, y.color, y.clip)
                );
            }
            for s in &mut samples {
                s.sort_unstable();
            }
            println!(
                "stride {stride}, {n} build/replay median us {} {}",
                samples[0][17], samples[1][17]
            );
        }
    }
    editor::measure();
}

mod editor {
    use kui_core::{Core, EditOptions, FontFamily, NodeSpec, Size, TextStyle};

    fn doc(lines: usize) -> String {
        let mut s = String::new();
        for i in 0..lines {
            s.push_str(&format!(
                "line {i}: the quick brown fox jumps over the lazy dog {i}\n"
            ));
        }
        s
    }

    fn frame(core: &mut Core, initial: &str) {
        let mut ui = core.frame(Size::new(1200.0, 800.0), 2.0);
        ui.configure_root(NodeSpec::column().fill().scroll_y());
        let spec = NodeSpec::column().grow_width().pad(20.0);
        ui.text_edit(
            "doc",
            initial,
            &EditOptions {
                style: TextStyle::new(14.0).family(FontFamily::Mono),
                multiline: true,
                autofocus: true,
                ..Default::default()
            },
            spec,
        );
        ui.finish();
    }

    /// A core showing the document, its caches warm.
    fn warm(lines: usize) -> (Core, String) {
        let text = doc(lines);
        let mut core = Core::new();
        frame(&mut core, &text);
        frame(&mut core, &text);
        (core, text)
    }

    pub fn measure() {
        for lines in [500, 10_000, 50_000] {
            let (mut c, text) = warm(lines);
            let mut vals = vec![];
            for i in 0..30 {
                frame(&mut c, &text);
                let t = std::time::Instant::now();
                std::hint::black_box(c.access_tree().hash);
                if i > 2 {
                    vals.push(t.elapsed().as_nanos());
                }
            }
            vals.sort();
            println!(
                "{} lines {} bytes, access median {} ns",
                lines,
                text.len(),
                vals[vals.len() / 2]
            );
        }
    }
}
