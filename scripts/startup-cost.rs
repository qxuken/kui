//! One launch per process so the installed-font catalog starts empty.
//! Pass a font directory and a family to also exercise bundled faces.
use kui_native::{Size, TextStyle, system};
use std::time::Instant;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let dir = args.next();
    let family = args.next();
    assert!(
        args.next().is_none(),
        "usage: startup-cost [font-dir [family]]"
    );

    let start = Instant::now();
    let session = system::new_session();
    let catalog = Instant::now();
    let mut core = system::core_in(&session);
    let built = Instant::now();
    let faces = dir.map_or(0, |path| {
        let count = core.load_fonts_dir(path);
        assert!(count > 0, "no usable bundled fonts");
        count
    });
    let mut style = TextStyle::new(16.);
    if let Some(name) = family {
        let id = core
            .add_system_font(name.to_str().unwrap())
            .expect("unknown family");
        style = style.font(id);
    }
    let ready = Instant::now();
    let mut ui = core.frame(Size::new(800., 600.), 1.);
    ui.text("A first line of text", style);
    ui.finish();
    let done = Instant::now();
    let quads = core.drawn().0.quads.len();
    assert!(quads > 0);
    println!(
        "{} {} {} {} {} {} {} {}",
        (catalog - start).as_micros(),
        (built - catalog).as_micros(),
        (ready - built).as_micros(),
        (done - ready).as_micros(),
        (done - start).as_micros(),
        faces,
        core.system_font_families().len(),
        quads
    );
}
