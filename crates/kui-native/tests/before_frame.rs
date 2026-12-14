//! Queued input must reach the last tree before a fresh frame resets it.
use kui_native::{App, Core, InputEvent, Message, MouseButton, NodeSpec, Ui, UiEvent, Vec2};

#[derive(Message, Clone, Debug, PartialEq)]
enum Msg {
    Add,
}

#[derive(Default)]
struct Queued {
    send: bool,
    count: u64,
    built: u64,
}
impl App for Queued {
    fn before_frame(&mut self, core: &mut Core) {
        if !std::mem::take(&mut self.send) {
            return;
        }
        for input in [
            InputEvent::CursorMoved(Vec2::new(20.0, 20.0)),
            InputEvent::MouseDown {
                button: MouseButton::Primary,
                clicks: 1,
            },
            InputEvent::MouseUp {
                button: MouseButton::Primary,
            },
        ] {
            for event in core.handle_input(input) {
                self.on_event_with(event, core);
            }
        }
    }
    fn view(&mut self, ui: &mut Ui<'_>) {
        self.built = self.count;
        ui.leaf_keyed("add", NodeSpec::row().size(80.0, 40.0).on_click(Msg::Add));
    }
    fn view_state(&self) -> Option<u64> {
        Some(self.count)
    }
    fn on_event(&mut self, event: UiEvent) {
        if event.message::<Msg>() == Some(Msg::Add) {
            self.count += 1;
        }
    }
}

#[test]
fn queued_input_uses_last_tree_and_updates_the_frame_about_to_draw() {
    let mut runner =
        kui_native::app("queued input").open_headless(Queued::default(), 200.0, 100.0, 1.0);
    runner.turn();
    assert_eq!(runner.app_mut().count, 0);
    runner.app_mut().send = true;
    runner.waker().wake();
    runner.turn();
    assert_eq!(
        runner.app_mut().count,
        1,
        "the click reached the preceding frame's node"
    );
    assert_eq!(
        runner.app_mut().built,
        1,
        "the next view sees the edit, including with view_state caching"
    );
    runner.waker().wake();
    runner.turn();
    assert_eq!(runner.app_mut().count, 1, "queued input is drained once");
}

#[test]
fn drive_drains_queued_input_before_rebuilding() {
    let mut app = Queued::default();
    let mut d = kui_native::testing::Drive::new(Core::new(), 200., 100.);
    d.frame(&mut app);
    app.send = true;
    d.frame(&mut app);
    assert_eq!((app.count, app.built), (1, 1));
}

#[test]
fn lazy_crossing_prepares_once_and_delivers_one_decision() {
    #[derive(Default)]
    struct Branch {
        queued: Queued,
        prepares: u32,
        views: u32,
        queries: u32,
    }
    impl App for Branch {
        fn before_frame(&mut self, core: &mut Core) {
            self.prepares += 1;
            self.queued.before_frame(core);
        }
        fn view(&mut self, ui: &mut Ui<'_>) {
            self.views += 1;
            self.queued.view(ui);
            ui.with_keyed("row", NodeSpec::row().grow_width().gap(10.), |ui| {
                ui.leaf_keyed("label", NodeSpec::row().size(100., 20.));
                ui.lazy_with(
                    kui_core::LazySpec::needs(kui_core::Needs::w(200.))
                        .on_query(kui_core::Value::str("lazy")),
                    |ui| {
                        ui.leaf_keyed("wide", NodeSpec::column().grow_width().height(50.));
                    },
                )
                .fallback(|ui| {
                    ui.leaf_keyed("small", NodeSpec::row().size(30., 20.));
                });
            });
        }
        fn on_event(&mut self, ev: UiEvent) {
            if ev.event == kui_core::EventKind::Query {
                self.queries += 1;
            }
        }
    }
    let mut app = Branch::default();
    let mut drive = kui_native::testing::Drive::new(Core::new(), 600., 400.);
    drive.frame(&mut app);
    assert_eq!((app.prepares, app.views, app.queries), (1, 2, 1));
    assert!(drive.key_of("wide").is_some());
    assert!(drive.key_of("small").is_none());
    drive.frame(&mut app);
    assert_eq!((app.prepares, app.views, app.queries), (2, 3, 1));
    app.queued.send = true;
    drive.viewport.w = 240.;
    drive.frame(&mut app);
    assert_eq!((app.prepares, app.views, app.queries), (3, 5, 2));
    assert_eq!((app.queued.count, app.queued.built), (1, 1));
    assert!(drive.key_of("small").is_some());
    assert!(drive.key_of("wide").is_none());
}
