//! Compare identical animation frames across releases, independent of cadence.
//! The normal probe windows remain the check on actual GPU output.
use kui_native::{App, QuadKind, Size, system};
use std::{collections::hash_map::DefaultHasher, hash::Hasher};

mod probe {
    // Run the real probe's view, including its normal counters and layout.
    #![allow(dead_code)]
    include!("../src/main.rs");
    pub fn new() -> impl App {
        Scene::default()
    }
}

fn main() {
    let mut app = probe::new();
    let mut core = system::core_in(&system::new_session());
    let mut hash = DefaultHasher::new();
    for frame in 1..=1440 {
        let mut ui = core.frame(Size::new(640., 560.), 2.);
        app.view(&mut ui);
        ui.finish();
        let (list, atlas) = core.output();
        assert!(!list.quads.is_empty());
        hash.write_usize(list.quads.len());
        for quad in &list.quads {
            let r = quad.rect;
            let c = quad.color;
            for value in [r.x, r.y, r.w, r.h, c.r, c.g, c.b, c.a] {
                hash.write_u32(value.to_bits());
            }
            hash.write_u32(quad.kind as u32);
            if matches!(
                quad.kind,
                QuadKind::GlyphMask | QuadKind::GlyphColor | QuadKind::GlyphSubpixel
            ) {
                // The same glyph may now be packed at a different location.
                let [x, y, w, h] = quad.uv;
                hash.write_u32(w);
                hash.write_u32(h);
                for row in y..y + h {
                    let i = ((row * atlas.size + x) * 4) as usize;
                    hash.write(&atlas.pixels[i..i + (w * 4) as usize]);
                }
            }
        }
        atlas.mark_uploaded();
        let side = atlas.size;
        if matches!(frame, 1 | 240 | 720 | 1440) {
            println!(
                "check {frame} {:016x} {} {}",
                hash.finish(),
                side,
                core.text_cache_bytes()
            );
        }
    }
}
