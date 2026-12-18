//! macOS platform text shaping only, bypassing GPUI's window and line cache.
//! Compare the installed text backend to the old no-fonts build's placeholder.
#[path = "../../scene.rs"]
#[allow(dead_code)]
mod scene;
use gpui::{Font, FontRun, NoopTextSystem, PlatformTextSystem, px};
use std::{hint::black_box, time::Instant};

// Mac system header _time.h, CLOCK_PROCESS_CPUTIME_ID.
#[cfg(target_os = "macos")]
fn cpu_ns() -> u64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(id: u32) -> u64;
    }
    // SAFETY: The constant identifies a process clock. No pointers are passed.
    unsafe { clock_gettime_nsec_np(12) }
}

fn batch(system: &dyn PlatformTextSystem) -> [f64; 3] {
    let font_id = system.font_id(&Font::default()).unwrap();
    let mut samples = Vec::with_capacity(340);
    let mut start_cpu = 0;
    for n in 0..400 {
        if n == 60 {
            start_cpu = cpu_ns();
        }
        let start = Instant::now();
        for i in 0..25 {
            let t = scene::label(i, n);
            black_box(system.layout_line(
                &t,
                px(14.),
                &[FontRun {
                    len: t.len(),
                    font_id,
                }],
            ));
        }
        if n >= 60 {
            samples.push(start.elapsed().as_nanos());
        }
    }
    let mean_cpu_us = (cpu_ns() - start_cpu) as f64 / 340_000.;
    samples.sort_unstable();
    [
        samples[170] as f64 / 1000.,
        samples[322] as f64 / 1000.,
        mean_cpu_us,
    ]
}

fn main() {
    let platform = gpui_platform::current_platform(true);
    let fonts = platform.text_system();
    let noop = NoopTextSystem::new();
    let mut systems: [(&str, &dyn PlatformTextSystem); 2] =
        [("platform", fonts.as_ref()), ("noop", &noop)];
    println!("trial,backend,p50_us,p95_us,mean_cpu_us");
    for trial in 0..10 {
        for (name, system) in systems {
            let [p50, p95, mean_cpu_us] = batch(system);
            println!("{trial},{name},{p50:.1},{p95:.1},{mean_cpu_us:.1}");
        }
        systems.reverse();
    }
}
