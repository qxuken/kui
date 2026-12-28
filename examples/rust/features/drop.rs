//! A drop zone, declared rather than tracked
//! (`docs/adr/0031-a-drop-zone-is-a-row-and-the-files-are-an-event.md`).
//! Drag files in from a file manager:
//!
//! - `on_drop`: the box is a zone, and the files over it arrive as four
//!   phases of one event — `enter`, `move`, `leave`, `drop` — with their
//!   paths and the pointer's position;
//! - `drop_bg`: the zone lights while they hover, swapped by the core the
//!   way `hover_bg` is, with no state in the view;
//! - a button inside the zone is the zone's: files over it land here;
//! - the banner the view shows in answer to `enter` is a float over the
//!   zone that is no zone, and the files look past it — the flicker
//!   HTML's `dragleave` is known for cannot happen;
//! - the second box below takes nothing: over it the cursor shows the
//!   not-allowed circle and a release there slides the icon home;
//! - "Open…" asks for the platform's Open dialog instead (backlog C51):
//!   `ui.request_files`, answered by one `files` event whose `paths` are
//!   what a drop's are, so the same list takes both.
//!
//! Run: cargo run -p kui-native --example drop [-- --headless]
//! Use `-- --two-zones` for the 400 × 240 file drag probe (W19).

use kui_devtools::{Drive, Example};
use kui_native::event::DropPhase;
use kui_native::{
    Align, App, Core, Event, FileDialog, FloatConfig, NodeSpec, TextStyle, Ui, UiEvent, Value, Vec2,
};

#[derive(Default)]
struct Drop {
    two_zones: bool,
    previous: Option<(kui_native::Key, DropPhase)>,
    last: Option<(kui_native::Key, DropPhase, Option<Vec2>)>,
    /// What landed, newest last.
    landed: Vec<String>,
    /// The files over the zone right now, from `enter` / `leave`.
    hovering: Vec<String>,
    /// Where they are, from `move`.
    at: Option<(f32, f32)>,
    events: u32,
    cleared: u32,
    /// "Open…" was clicked: the next view asks for the dialog. `on_event`
    /// has no `Ui` to ask with, so the ask is the view's.
    open: bool,
}

impl App for Drop {
    fn view(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        if self.two_zones {
            ui.with(NodeSpec::row().fill(), |ui| {
                for label in ["Left", "Right"] {
                    ui.with_keyed(
                        label,
                        NodeSpec::column()
                            .fill()
                            .pad(16.)
                            .bg(t.surface)
                            .drop_bg(t.accent.with_alpha(0.35))
                            .border(1., t.border)
                            .on_drop(label),
                        |ui| ui.text(label, TextStyle::new(16.)),
                    );
                }
            });
            return;
        }
        if std::mem::take(&mut self.open) {
            // One ask at a time: a click while the dialog is up asks for
            // nothing more.
            ui.request_files(
                FileDialog::open()
                    .multiple()
                    .title("Add files")
                    .tag(Value::str("add")),
            );
        }
        ui.with(
            NodeSpec::column()
                .fill()
                .pad(24.0)
                .gap(14.0)
                .cross_align(Align::Start),
            |ui| {
                ui.text(
                    "on_drop + drop_bg · drag files from a file manager onto the zone",
                    TextStyle::new(12.0).color(t.muted),
                );
                ui.with_keyed(
                    "zone",
                    NodeSpec::column()
                        .size(400.0, 180.0)
                        .pad(14.0)
                        .gap(8.0)
                        .radius(10.0)
                        .bg(t.surface)
                        .drop_bg(t.accent.with_alpha(0.35))
                        .border(1.0, t.border)
                        .on_drop("zone"),
                    |ui| {
                        let heading = if self.hovering.is_empty() {
                            "drop files here".to_string()
                        } else {
                            format!("{} file(s) over the zone", self.hovering.len())
                        };
                        ui.text(&heading, TextStyle::new(14.0));
                        if let Some((x, y)) = self.at {
                            ui.text(
                                &format!("pointer at {x:.0}, {y:.0}"),
                                TextStyle::new(12.0).color(t.faint),
                            );
                        }
                        // Inside the zone: a button, and files over it are
                        // the zone's — no `on_drop` of its own.
                        ui.text_in_keyed(
                            "clear",
                            NodeSpec::row()
                                .pad_xy(12.0, 6.0)
                                .radius(6.0)
                                .bg(t.raised)
                                .hover_bg(t.hover)
                                .on_click(Value::map([("kind", Value::str("clear"))]))
                                .label("Clear"),
                            "Clear the list",
                            TextStyle::new(12.0),
                        );
                        ui.text_in_keyed(
                            "open",
                            NodeSpec::row()
                                .pad_xy(12.0, 6.0)
                                .radius(6.0)
                                .bg(t.raised)
                                .hover_bg(t.hover)
                                .on_click(Value::map([("kind", Value::str("open"))]))
                                .label("Open…"),
                            "Open…",
                            TextStyle::new(12.0),
                        );
                        // What an app shows in answer to `enter`: a banner
                        // floated over the zone. It takes no files, so
                        // the files look past it (decision 2) — the zone
                        // stays lit and hears `move`, not `leave`.
                        if !self.hovering.is_empty() {
                            ui.text_in_keyed(
                                "banner",
                                NodeSpec::row()
                                    .float(
                                        FloatConfig::parent()
                                            .inside(Align::Center, Align::End)
                                            .offset(0.0, -8.0),
                                    )
                                    .pad_xy(14.0, 8.0)
                                    .radius(8.0)
                                    .bg(t.accent)
                                    .hoverable(),
                                "release to add",
                                TextStyle::new(12.0)
                                    .color(kui_native::widgets::readable_on(t.accent)),
                            );
                        }
                    },
                );
                ui.text_in_keyed(
                    "nowhere",
                    NodeSpec::row()
                        .width(400.0)
                        .pad(12.0)
                        .radius(10.0)
                        .bg(t.surface)
                        .border(1.0, t.border)
                        .hoverable(),
                    "not a zone · the cursor says no, a release slides home",
                    TextStyle::new(12.0).color(t.muted),
                );
                ui.text(
                    &format!(
                        "landed: {}",
                        if self.landed.is_empty() {
                            "nothing yet".to_string()
                        } else {
                            self.landed.join(", ")
                        }
                    ),
                    TextStyle::new(12.0),
                );
                ui.text(
                    &format!("{} drop events · cleared {}×", self.events, self.cleared),
                    TextStyle::new(12.0).color(t.faint),
                );
            },
        );
    }

    fn on_event(&mut self, ev: UiEvent) {
        let d = match ev.read() {
            // The dialog's answer: the same paths a drop carries, none when
            // it was cancelled.
            Event::Files(paths) => {
                self.landed.extend(paths);
                return;
            }
            Event::Drop(d) => d,
            // The buttons' clicks, each the message it declared.
            _ => {
                match ev
                    .message::<Value>()
                    .as_ref()
                    .and_then(|m| m.get_str("kind"))
                {
                    Some("clear") => {
                        self.landed.clear();
                        self.cleared += 1;
                    }
                    Some("open") => self.open = true,
                    _ => {}
                }
                return;
            }
        };
        self.events += 1;
        let at = d.pos.map(|p| (p.x, p.y));
        if self.two_zones {
            let zone = ev.payload.get_str("tag").expect("drop zone name");
            let point = at.map_or_else(String::new, |(x, y)| format!(" at ({x}, {y})"));
            println!("{zone} {:?}{point} · {} file(s)", d.phase, d.paths.len());
            self.previous = self.last.map(|(key, phase, _)| (key, phase));
            self.last = Some((ev.key, d.phase, d.pos));
        }
        match d.phase {
            DropPhase::Enter => {
                self.hovering = d.paths;
                self.at = at;
            }
            DropPhase::Move => self.at = at,
            DropPhase::Leave => {
                self.hovering.clear();
                self.at = None;
            }
            DropPhase::Drop => {
                self.hovering.clear();
                self.at = None;
                self.landed.extend(d.paths);
            }
        }
    }
}

impl Example for Drop {
    const FLAGS: &'static [(&'static str, &'static str)] = &[(
        "--two-zones",
        "log drag phases and logical positions across adjacent zones",
    )];

    fn dock(&self) -> kui_devtools::Dock {
        if self.two_zones {
            kui_devtools::Dock::Off
        } else {
            kui_devtools::Dock::Right
        }
    }

    fn window(&self) -> kui_devtools::Window {
        if self.two_zones {
            return kui_devtools::Window::default().size(400., 240.);
        }
        kui_devtools::Window::default().size(460.0, 440.0)
    }

    /// Files in from the OS, headlessly: over the zone, over its button,
    /// over the banner the view showed, off every zone, and landed.
    fn headless(&mut self, core: &mut Core) -> Result<(), String> {
        if self.two_zones {
            use kui_native::InputEvent::{DragCancel, DragFiles, DropFiles};
            let mut d = Drive::new(core, 400., 240.);
            d.frame(self);
            let left = d.key_of("Left").ok_or("no left zone")?;
            let right = d.key_of("Right").ok_or("no right zone")?;
            let paths = vec!["/tmp/a.txt".to_string()];
            let over = |x| DragFiles {
                paths: paths.clone(),
                at: Vec2::new(x, 95.),
            };
            for (event, zone, phase, x) in [
                (over(90.), left, DropPhase::Enter, Some(90.)),
                (over(180.), left, DropPhase::Move, Some(180.)),
                (over(300.), right, DropPhase::Enter, Some(300.)),
                (DragCancel, right, DropPhase::Leave, None),
                (over(300.), right, DropPhase::Enter, Some(300.)),
                (
                    DropFiles {
                        paths: paths.clone(),
                        at: Vec2::new(340., 95.),
                    },
                    right,
                    DropPhase::Drop,
                    Some(340.),
                ),
            ] {
                let crossing = d.core.drop_target() == Some(left) && zone == right;
                self.last = None;
                d.input(self, event);
                d.check(
                    self.previous == crossing.then_some((left, DropPhase::Leave))
                        && self.last == Some((zone, phase, x.map(|x| Vec2::new(x, 95.)))),
                    "drag reached the expected zone, phase and logical point in order",
                )?;
                d.frame(self);
            }
            return d.check(
                self.events == 7 && self.landed == paths && d.core.drop_target().is_none(),
                "one drop and no hover",
            );
        }
        let mut d = Drive::new(core, 460.0, 440.0);
        d.frame(self);
        let zone = d.key_of("zone").ok_or("no zone")?;
        let zone_rect = d.rect_of(zone).ok_or("the zone has no rect")?;
        let paths = vec!["/tmp/a.txt".to_string(), "/tmp/b.png".to_string()];
        let inside = Vec2::new(zone_rect.x + 30.0, zone_rect.y + 30.0);
        d.input(
            self,
            kui_native::InputEvent::DragFiles {
                paths: paths.clone(),
                at: inside,
            },
        );
        d.check(
            self.hovering.len() == 2 && d.core.drop_target() == Some(zone),
            "files over the zone: `enter`, and the zone is the target",
        )?;
        d.frame(self);
        d.check(d.core.is_drop_target(zone), "the zone reads lit")?;
        // Over the button inside it: the zone's still.
        let button = d.key_of("clear").ok_or("no button")?;
        let br = d.rect_of(button).ok_or("the button has no rect")?;
        d.input(
            self,
            kui_native::InputEvent::DragFiles {
                paths: paths.clone(),
                at: Vec2::new(br.x + 4.0, br.y + 4.0),
            },
        );
        d.check(
            self.hovering.len() == 2 && self.events == 2,
            "over the button inside the zone: a `move` on the zone, not a leave",
        )?;
        // Over the banner the view showed on enter: looked past.
        d.frame(self);
        let banner = d.key_of("banner").ok_or("the view showed no banner")?;
        let bn = d.rect_of(banner).ok_or("the banner has no rect")?;
        d.input(
            self,
            kui_native::InputEvent::DragFiles {
                paths: paths.clone(),
                at: Vec2::new(bn.x + 4.0, bn.y + 4.0),
            },
        );
        d.check(
            self.hovering.len() == 2 && d.core.drop_target() == Some(zone),
            "over the banner: the files look past it to the zone",
        )?;
        // Off every zone: leave, nothing lit.
        let nowhere = d.key_of("nowhere").ok_or("no second box")?;
        let nr = d.rect_of(nowhere).ok_or("the second box has no rect")?;
        d.input(
            self,
            kui_native::InputEvent::DragFiles {
                paths: paths.clone(),
                at: Vec2::new(nr.x + 4.0, nr.y + 4.0),
            },
        );
        d.check(
            self.hovering.is_empty() && d.core.drop_target().is_none(),
            "over the box that is no zone: `leave`, and no target",
        )?;
        // Back in, and released: landed, no leave after.
        d.input(
            self,
            kui_native::InputEvent::DragFiles {
                paths: paths.clone(),
                at: inside,
            },
        );
        let before = self.events;
        d.input(
            self,
            kui_native::InputEvent::DropFiles { paths, at: inside },
        );
        d.check(
            self.landed.len() == 2 && self.hovering.is_empty() && self.events == before + 1,
            "released over the zone: `drop` with both paths, and no `leave` after it",
        )?;
        d.frame(self);
        d.check(!d.core.is_drop_target(zone), "and nothing is lit")?;
        d.click_key(self, button);
        d.check(
            self.landed.is_empty() && self.cleared == 1,
            "the button inside still clicks",
        )?;

        // "Open…": the view asks, the host (this drive) takes the ask and
        // answers it, and the answer lands in the same list.
        let open = d.key_of("open").ok_or("no Open button")?;
        d.click_key(self, open);
        d.frame(self);
        let asks = d.core.take_file_requests();
        d.check(
            asks.len() == 1 && asks[0].multiple && asks[0].tag == Value::str("add"),
            "Open… asks the host for one multiple-file dialog, tagged",
        )?;
        d.check(
            d.core.awaiting_files(),
            "and the ask stays out until it is answered",
        )?;
        d.click_key(self, open);
        d.frame(self);
        let again = d.core.take_file_requests();
        d.check(
            again.is_empty(),
            "a second click while it is up asks for nothing more",
        )?;
        d.input(
            self,
            kui_native::InputEvent::Files(vec!["/tmp/c.md".to_string()]),
        );
        d.check(
            self.landed == ["/tmp/c.md"] && !d.core.awaiting_files(),
            "the answer lands like a drop, and the ask is spent",
        )?;
        d.click_key(self, open);
        d.frame(self);
        d.core.take_file_requests();
        d.input(self, kui_native::InputEvent::Files(Vec::new()));
        d.check(
            self.landed.len() == 1,
            "a cancelled dialog answers with no paths, and nothing lands",
        )
    }
}

kui_devtools::main!(Drop {
    two_zones: std::env::args().any(|arg| arg == "--two-zones"),
    ..Drop::default()
});
