//! Canvas 2D pixel fixture for canvas-smoke.mjs.

#![cfg(target_arch = "wasm32")]

use kui_core::{Color, Drawing, NodeSpec, Rect, Ui};
use kui_web::{App, Runner};
use std::cell::Cell;

struct AppModel;

thread_local! {
    static MOVED: Cell<bool> = const { Cell::new(false) };
}

#[unsafe(no_mangle)]
pub extern "C" fn move_marker() {
    MOVED.set(true);
}

impl App for AppModel {
    fn view(&mut self, ui: &mut Ui<'_>) {
        ui.configure_root(NodeSpec::column().fill().bg(Color::BLACK));
        let scene = Drawing::record(|p| {
            p.rect(Rect::new(0., 0., 90., 20.), Color::hex(0x0000ffff));
        })
        .unwrap();
        let marker = Drawing::record(|p| {
            let x = if MOVED.get() { 16. } else { 12. };
            p.rect(Rect::new(x, 5., 3., 10.), Color::hex(0xff0000ff));
        })
        .unwrap();
        let scaled = NodeSpec::column()
            .size(20., 20.)
            .pivot(0., 0.)
            .scale_x(2.)
            .radius(6.);
        ui.canvas(&[scene.clone(), marker], scaled.clone());
        ui.open(NodeSpec::column().size(36., 20.).clip());
        ui.canvas(&[scene], scaled);
        ui.close();
        ui.open(NodeSpec::column().size(8., 8.).bg(Color::WHITE));
        ui.close();
    }
}

#[path = "../../crates/kui-web/host.rs"]
mod host;

fn make_runner() -> Runner<AppModel> {
    Runner::new(AppModel, &host::session())
}
