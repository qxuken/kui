#[path = "../../scene.rs"]
mod scene;
use kui_native::{App, Color, NodeSpec, TextStyle, Ui};
use scene::{Scene, label, shade};

impl App for Scene {
    #[cfg(any(feature = "small-cache", feature = "frame-stats"))]
    fn before_frame(&mut self, core: &mut kui_native::Core) {
        #[cfg(feature = "small-cache")]
        core.set_text_cache_budget(4 << 20);
        #[cfg(feature = "frame-stats")]
        if core.stats.total == 240 {
            // Only print after all 120 measured frames have completed.
            let rows: Vec<_> = core
                .stats
                .iter()
                .map(|s| {
                    [
                        s.view_ms,
                        s.layout_ms,
                        s.render_ms,
                        s.maintenance_ms,
                        s.work(),
                    ]
                })
                .collect();
            println!("phases {rows:?}");
        }
    }

    fn view(&mut self, ui: &mut Ui<'_>) {
        let n = self.tick();
        ui.with(NodeSpec::column().fill(), |ui| {
            if let Some(sample) = self.sample {
                let color = |c: u32| Color::rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8);
                sample.rows(n, |height, bg, cells| {
                    let row = NodeSpec::row()
                        .size(640., height as f32)
                        .pad_xy(20., 0.)
                        .cross_align(kui_native::Align::Center)
                        .bg(color(bg));
                    ui.with(row, |ui| {
                        for cell in cells {
                            let spec = NodeSpec::row().width(cell.width as f32);
                            if let Some(text) = &cell.text {
                                ui.text_in(
                                    spec,
                                    text.as_ref(),
                                    TextStyle::new(cell.size as f32)
                                        .color(color(cell.color))
                                        .nowrap(),
                                );
                            } else {
                                ui.leaf(spec.height(cell.size as f32).bg(color(cell.color)));
                            }
                        }
                    });
                });
            } else if self.grid {
                for y in 0..100 {
                    ui.with(NodeSpec::row().height(5.), |ui| {
                        for x in 0..100 {
                            let color = Color::rgb8(shade(x, y, n), 132, 174);
                            ui.leaf(NodeSpec::row().size(5., 5.).bg(color));
                        }
                    });
                }
            } else {
                for i in 0..25 {
                    ui.text_in(
                        NodeSpec::row().height(20.),
                        &label(i, n),
                        TextStyle::new(14.).color(ui.theme().fg),
                    );
                }
            }
        });
        if self.active {
            ui.request_frame();
        }
        self.mark();
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    kui_native::app("Probe")
        .size(640., 560.)
        .run(Scene::default())
}
