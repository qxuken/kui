//! A settings row changes direction as the window narrows. A chart
//! gives way to a single reading when it runs out of room.
//!
//! Run: cargo run -p kui-native --example tutorial_08b_conditions
//! Test: cargo test -p kui-native --example tutorial_08b_conditions

use kui_native::{
    Align, App, Cond, Dir, Message, Needs, NodeSpec, TextStyle, Ui, UiEvent, widgets,
};

#[derive(Message, Clone)]
enum Msg {
    ToggleCache,
}

struct Latency {
    cached: bool,
}

impl App for Latency {
    fn view(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        ui.with(
            NodeSpec::column().fill().pad(20.0).gap(20.0).bg(t.bg),
            |ui| {
                // ANCHOR: rules
                let settings = NodeSpec::row()
                    .grow_width()
                    .gap(16.0)
                    .when(Cond::width_below(560.0).band(16.0), |p| {
                        p.dir(Dir::Column).gap(6.0).hide("hint")
                    });
                ui.with_keyed("settings", settings, |ui| {
                    ui.text("Requests", TextStyle::new(18.0).color(t.fg));
                    widgets::switch(ui, "Use cache", self.cached, Msg::ToggleCache);
                    ui.text_in_keyed(
                        "hint",
                        NodeSpec::row(),
                        "Compare the last eight requests",
                        TextStyle::new(13.0).color(t.muted),
                    );
                });
                // ANCHOR_END: rules

                // ANCHOR: chart
                let samples = if self.cached {
                    [10, 15, 12, 9, 14, 18, 12, 11]
                } else {
                    [44, 55, 32, 39, 48, 70, 51, 45]
                };
                ui.with(NodeSpec::row().grow_width().gap(12.0), |ui| {
                    ui.text("Latency", TextStyle::new(14.0).color(t.fg));
                    ui.lazy(Needs::w(320.0), |ui| {
                        let bars = NodeSpec::row()
                            .grow_width()
                            .height(80.0)
                            .gap(4.0)
                            .cross_align(Align::End);
                        ui.with_keyed("chart", bars, |ui| {
                            for ms in samples {
                                ui.leaf(
                                    NodeSpec::row().grow_width().height(ms as f32).bg(t.accent),
                                );
                            }
                        });
                    })
                    .fallback(|ui| {
                        ui.text(
                            &format!("{} ms", samples[7]),
                            TextStyle::new(14.0).color(t.fg),
                        );
                    });
                });
                // ANCHOR_END: chart
            },
        );
    }

    fn on_event(&mut self, ev: UiEvent) {
        if let Some(Msg::ToggleCache) = ev.message() {
            self.cached = !self.cached;
        }
    }
}

pub(crate) fn main() -> Result<(), Box<dyn std::error::Error>> {
    kui_native::app("Conditions")
        .size(660.0, 220.0)
        .min_size(300.0, 200.0)
        .run(Latency { cached: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_native::{Core, testing::Drive};

    #[test]
    fn resizing_changes_the_row_and_the_chart_in_the_same_frame() {
        let mut app = Latency { cached: false };
        let mut d = Drive::new(Core::new(), 660.0, 220.0);
        d.frame(&mut app);
        let settings = d.key_of("settings").unwrap();
        assert_eq!(d.core.matched_rules(settings), 0);
        let chart = d.key_of("chart").unwrap();
        assert_eq!(d.rect_of(chart).unwrap().w, 320.0);

        d.viewport.w = 340.0;
        d.frame(&mut app);
        assert_eq!(d.core.matched_rules(settings), 1);
        assert!(d.key_of("chart").is_none());
        assert!(d.key_named("45 ms").is_some());
        assert!(d.warnings().is_empty());
    }

    #[test]
    fn the_narrow_view_shows_the_latest_sample_for_each_setting() {
        let mut app = Latency { cached: false };
        let mut d = Drive::new(Core::new(), 340.0, 220.0).framing();
        d.frame(&mut app);
        assert!(d.key_named("45 ms").is_some());
        let switch = d.key_named("Use cache").unwrap();
        d.click_key(&mut app, switch);
        assert!(d.key_named("11 ms").is_some());
        assert!(d.warnings().is_empty());
    }
}
