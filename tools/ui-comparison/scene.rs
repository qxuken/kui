// Each application emits one marker per call to its view, before layout/present
// for deferred renderers. The parent measures CPU across the whole process tree.
use std::cell::Cell;
use std::time::Instant;

#[path = "samples.rs"]
pub mod samples;

pub struct Scene {
    pub sample: Option<samples::Sample>,
    pub grid: bool,
    pub active: bool,
    changing: bool,
    count: Cell<u32>,
    start: Instant,
}

impl Default for Scene {
    fn default() -> Self {
        let mode = std::env::var("SCENE").unwrap_or_default();
        Self {
            sample: samples::Sample::parse(&mode),
            grid: mode == "grid",
            active: mode != "idle",
            changing: mode != "idle" && mode != "repeat",
            count: Cell::new(0),
            start: Instant::now(),
        }
    }
}

impl Scene {
    pub fn tick(&self) -> u32 {
        let n = self.count.get();
        self.count.set(n + 1);
        if self.changing { n } else { 0 }
    }

    pub fn mark(&self) {
        println!("sample {}", self.start.elapsed().as_micros());
    }
}

pub fn label(row: u32, n: u32) -> String {
    format!(
        "Worker {row:02}    completed {:05} jobs",
        (n + row * 11) % 100000
    )
}

pub fn shade(x: u32, y: u32, n: u32) -> u8 {
    ((x + y + n) % 128 + 64) as u8
}
