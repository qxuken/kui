#[path = "../../scene.rs"]
mod scene;
use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use scene::{Scene, label, shade};

impl Render for Scene {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let n = self.tick();
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x111111))
            .text_size(px(14.))
            .line_height(px(20.));
        if let Some(sample) = self.sample {
            let mut rows = Vec::new();
            sample.rows(n, |height, bg, cells| {
                let mut row = div()
                    .flex()
                    .items_center()
                    .w(px(640.))
                    .h(px(height as f32))
                    .px(px(20.))
                    .bg(rgb(bg));
                for cell in cells {
                    let item = div().w(px(cell.width as f32));
                    row = row.child(if let Some(text) = &cell.text {
                        item.text_color(rgb(cell.color))
                            .text_size(px(cell.size as f32))
                            .line_height(px(cell.size as f32 + 5.))
                            .whitespace_nowrap()
                            .child(text.to_string())
                    } else {
                        item.bg(rgb(cell.color)).h(px(cell.size as f32))
                    });
                }
                rows.push(row);
            });
            root = root.children(rows);
        } else if self.grid && cfg!(feature = "paint") {
            root = root.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        for y in 0..100 {
                            for x in 0..100 {
                                let color = (u32::from(shade(x, y, n)) << 16) | 0x84ae;
                                let pos = bounds.origin
                                    + gpui::point(px(x as f32 * 5.), px(y as f32 * 5.));
                                let rect = Bounds::new(pos, size(px(5.), px(5.)));
                                window.paint_quad(gpui::fill(rect, rgb(color)));
                            }
                        }
                    },
                )
                .size(px(500.)),
            );
        } else if self.grid {
            for y in 0..100 {
                let mut row = div().flex().h(px(5.));
                for x in 0..100 {
                    let color = (u32::from(shade(x, y, n)) << 16) | 0x84ae;
                    row = row.child(div().size(px(5.)).bg(rgb(color)));
                }
                root = root.child(row);
            }
        } else {
            for i in 0..25 {
                root = root.child(div().h(px(20.)).child(label(i, n)));
            }
        }
        if self.active {
            window.request_animation_frame();
        }
        self.mark();
        root
    }
}

fn main() {
    // Run in a separate process so the check cannot warm the timed launch.
    // A NoopTextSystem also returns glyph IDs and line widths.
    if std::env::args().nth(1).as_deref() == Some("--check-text") {
        let system = gpui_platform::current_platform(false).text_system();
        let font_id = system.font_id(&gpui::font(".SystemUIFont")).unwrap();
        for ch in ['W', '0', '9'] {
            let params = gpui::RenderGlyphParams {
                font_id,
                glyph_id: system.glyph_for_char(font_id, ch).unwrap(),
                font_size: px(14.),
                subpixel_variant: gpui::point(0, 0),
                scale_factor: 2.,
                is_emoji: false,
                subpixel_rendering: false,
                dilation: 0,
            };
            let bounds = system.glyph_raster_bounds(&params).unwrap();
            let (_, pixels) = system.rasterize_glyph(&params, bounds).unwrap();
            assert!(pixels.iter().any(|&v| v != 0), "No ink for {ch}");
        }
        println!("verified GPUI glyphs");
        return;
    }
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.), px(560.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Scene::default()),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
