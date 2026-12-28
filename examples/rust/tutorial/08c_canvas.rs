//! A latency chart with a cursor. Click the canvas to read the next sample.
//!
//! Run: cargo run -p kui-native --example tutorial_08c_canvas
//! Test: cargo test -p kui-native --example tutorial_08c_canvas

use kui_native::{App, Color, Drawing, Message, NodeSpec, Rect, TextStyle, Ui, UiEvent, Vec2};

#[derive(Message, Clone)]
enum Msg {
    Next,
}

// ANCHOR: chart
const SAMPLES: [u32; 8] = [44, 55, 32, 39, 48, 70, 51, 45];
const WIDTH: f32 = 256.0;
const HEIGHT: f32 = 120.0;

fn point(i: usize) -> Vec2 {
    Vec2::new(16.0 + i as f32 * 32.0, 100.0 - SAMPLES[i] as f32)
}

struct Chart {
    trace: Drawing,
    selected: usize,
}

impl Chart {
    fn new() -> Self {
        let trace = Drawing::record(|p| {
            for y in [20.0, 40.0, 60.0, 80.0, 100.0] {
                p.rect(
                    Rect::new(-8.0, y, WIDTH + 16.0, 1.0),
                    Color::hex(0x334155ff),
                );
            }
            for i in 1..SAMPLES.len() {
                p.segment(point(i - 1), point(i), 3.0, Color::hex(0x5eead4ff));
            }
        })
        .unwrap();
        Self { trace, selected: 0 }
    }
}
// ANCHOR_END: chart

impl App for Chart {
    fn view(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        ui.with(
            NodeSpec::column().fill().center().gap(10.0).bg(t.bg),
            |ui| {
                let i = self.selected;
                let reading = format!("Request {} · {} ms", i + 1, SAMPLES[i]);
                ui.text(&reading, TextStyle::new(18.0).color(t.fg));

                // ANCHOR: canvas
                let at = point(i);
                let marker = Drawing::record(|p| {
                    let gold = Color::hex(0xfbbf24ff);
                    p.rect(Rect::new(at.x - 1.0, 0.0, 2.0, HEIGHT), gold);
                    p.rounded_rect(Rect::new(at.x - 6.0, at.y - 6.0, 12.0, 12.0), gold, 6.0);
                })
                .unwrap();
                ui.canvas(
                    &[self.trace.clone(), marker],
                    NodeSpec::row()
                        .size(WIDTH, HEIGHT)
                        .radius(12.0)
                        .bg(Color::hex(0x0f172aff))
                        .label("Next request")
                        .on_click(Msg::Next),
                );
                // ANCHOR_END: canvas

                ui.text(
                    "Click the chart to advance",
                    TextStyle::new(14.0).color(t.muted),
                );
            },
        );
    }

    // ANCHOR: input
    fn on_event(&mut self, ev: UiEvent) {
        if let Some(Msg::Next) = ev.message() {
            self.selected = (self.selected + 1) % SAMPLES.len();
        }
    }
    // ANCHOR_END: input
}

pub(crate) fn main() -> Result<(), Box<dyn std::error::Error>> {
    kui_native::app("Request latency")
        .size(360.0, 240.0)
        .min_size(280.0, 200.0)
        .run(Chart::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_native::{Core, KeyMods, testing::Drive};

    #[test]
    fn the_marker_and_oversized_grid_share_the_rounded_clip() {
        let mut app = Chart::new();
        let mut d = Drive::new(Core::new(), 360.0, 240.0);
        d.frame(&mut app);
        let chart = d.key_named("Next request").unwrap();
        let r = d.rect_of(chart).unwrap();
        let dl = d.core.output().0;
        let grid = dl.quads.iter().find(|q| q.rect.x == r.x - 8.0).unwrap();
        let dot = dl.quads.iter().find(|q| q.radius == [6.0; 4]).unwrap();
        assert_eq!(grid.clip, dot.clip);
        assert_eq!(dl.clip_of(grid).rect, r);
        assert_eq!(dl.clip_of(grid).radius, [12.0; 4]);
    }

    #[test]
    fn one_target_advances_over_both_layers_and_wraps() {
        let mut app = Chart::new();
        let mut d = Drive::new(Core::new(), 360.0, 240.0).framing();
        d.frame(&mut app);
        let chart = d.key_named("Next request").unwrap();
        let r = d.rect_of(chart).unwrap();
        assert_eq!((r.w, r.h), (WIDTH, HEIGHT));
        d.click(&mut app, r.x - 4.0, r.y + 20.0);
        assert_eq!(app.selected, 0);
        d.click(&mut app, r.x + point(0).x, r.y + point(0).y);
        assert!(d.key_named("Request 2 · 55 ms").is_some());
        for _ in 1..SAMPLES.len() {
            d.click_key(&mut app, chart);
        }
        assert!(d.key_named("Request 1 · 44 ms").is_some());
        d.key(&mut app, "tab", KeyMods::NONE);
        d.key(&mut app, "enter", KeyMods::NONE);
        assert!(d.key_named("Request 2 · 55 ms").is_some());
        assert!(d.warnings().is_empty());
    }
}
