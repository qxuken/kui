//! Run with and without new text content, without a window or GPU.
//! Hash sampled glyph bytes and screen positions outside the timed region.
#[allow(dead_code)]
#[path = "../../scene.rs"]
mod scene;

use kui_native::{Core, NodeSpec, QuadKind, Size, TextStyle, system};
use std::{hash::Hasher, time::Instant};

fn fingerprint(core: &mut Core, hash: &mut impl Hasher) {
    let (list, atlas) = core.output();
    assert!(!list.quads.is_empty());
    hash.write_usize(list.quads.len());
    for quad in &list.quads {
        for value in [quad.rect.x, quad.rect.y, quad.rect.w, quad.rect.h] {
            hash.write_u32(value.to_bits());
        }
        hash.write_u32(quad.kind as u32);
        if matches!(
            quad.kind,
            QuadKind::GlyphMask | QuadKind::GlyphColor | QuadKind::GlyphSubpixel
        ) {
            let [x, y, w, h] = quad.uv;
            for row in y..y + h {
                let start = ((row * atlas.size + x) * 4) as usize;
                hash.write(&atlas.pixels[start..start + w as usize * 4]);
            }
        }
    }
}

fn main() {
    let session = system::new_session();
    for mode in ["static", "stream", "revisit", "mixed"] {
        let mut core = system::core_in(&session);
        let mut samples = vec![];
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for n in 0..400 {
            let start = Instant::now();
            let mut ui = core.frame(Size::new(640., 560.), 2.);
            ui.with(NodeSpec::column().fill(), |ui| {
                for row in 0..25 {
                    let text = match mode {
                        "static" => scene::label(row, 0),
                        "stream" => scene::label(row, n),
                        "revisit" => scene::label(row, n.min(399 - n)),
                        _ => format!(
                            "{} {row} • {n}",
                            ["日本語", "السَّلَام", "🙂 café", "office", "אבג"][row as usize % 5]
                        ),
                    };
                    ui.text_in(
                        NodeSpec::row().height(20.),
                        &text,
                        TextStyle::new(14.).color(ui.theme().fg),
                    );
                }
            });
            ui.finish();
            let elapsed = start.elapsed().as_nanos();
            if n >= 60 {
                samples.push(elapsed);
            }
            if n % 31 == 0 || n == 399 {
                fingerprint(&mut core, &mut hash);
            }
            core.atlas.mark_uploaded();
        }
        samples.sort_unstable();
        println!(
            "{} p50_us={:.1} p95_us={:.1} cache_kib={} atlas={} fingerprint={:016x}",
            mode,
            samples[170] as f64 / 1000.,
            samples[322] as f64 / 1000.,
            core.text_cache_bytes() / 1024,
            core.atlas.size,
            hash.finish()
        );
    }
}
