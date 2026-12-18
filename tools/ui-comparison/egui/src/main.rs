#[path = "../../scene.rs"]
mod scene;
use eframe::egui::{self, Color32, RichText, vec2};
use scene::{Scene, label, shade};

impl eframe::App for Scene {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let n = self.tick();
        ui.spacing_mut().item_spacing = vec2(0., 0.);
        if let Some(sample) = self.sample {
            let color = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
            ui.spacing_mut().interact_size = vec2(0., 0.);
            sample.rows(n, |height, bg, cells| {
                let size = vec2(640., height as f32);
                ui.allocate_ui_with_layout(
                    size,
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.painter().rect_filled(ui.max_rect(), 0., color(bg));
                        ui.add_space(20.);
                        for cell in cells {
                            let width = cell.width as f32;
                            if let Some(text) = &cell.text {
                                let label = egui::Label::new(
                                    RichText::new(text.as_ref())
                                        .size(cell.size as f32)
                                        .color(color(cell.color)),
                                )
                                .halign(egui::Align::LEFT)
                                .truncate();
                                ui.add_sized([width, height as f32], label);
                            } else {
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(width, cell.size as f32),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(rect, 0., color(cell.color));
                            }
                        }
                    },
                );
            });
        } else if self.grid && cfg!(feature = "paint") {
            let (area, _) = ui.allocate_exact_size(vec2(500., 500.), egui::Sense::hover());
            for y in 0..100 {
                for x in 0..100 {
                    let color = Color32::from_rgb(shade(x, y, n), 132, 174);
                    let pos = area.min + vec2(x as f32 * 5., y as f32 * 5.);
                    let rect = egui::Rect::from_min_size(pos, vec2(5., 5.));
                    ui.painter().rect_filled(rect, 0., color);
                }
            }
        } else if self.grid {
            ui.spacing_mut().interact_size = vec2(5., 5.);
            for y in 0..100 {
                ui.horizontal(|ui| {
                    for x in 0..100 {
                        let color = Color32::from_rgb(shade(x, y, n), 132, 174);
                        let (rect, _) = ui.allocate_exact_size(vec2(5., 5.), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 0., color);
                    }
                });
            }
        } else {
            // Without a CentralPanel, eframe clears to near-black even
            // when the system theme supplies dark label text.
            for i in 0..25 {
                ui.add_sized(
                    [400., 20.],
                    egui::Label::new(
                        RichText::new(label(i, n))
                            .size(14.)
                            .color(Color32::from_gray(235)),
                    ),
                );
            }
        }
        if self.active {
            ui.ctx().request_repaint();
        }
        self.mark();
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([640., 560.]),
        ..Default::default()
    };
    eframe::run_native(
        "Probe",
        options,
        Box::new(|_| Ok(Box::new(Scene::default()))),
    )
}
