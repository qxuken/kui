// Included by memory-profile.py in a disposable copy of the runner.
use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counted;

static REQUESTED: AtomicUsize = AtomicUsize::new(0);
static USABLE: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" {
    fn mi_usable_size(ptr: *const u8) -> usize;
}

// SAFETY: every call is forwarded with its original pointer and layout.
// Ask mimalloc about the old pointer only while the allocation is live.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { self.record(mimalloc::MiMalloc.alloc(layout), layout.size()) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { self.record(mimalloc::MiMalloc.alloc_zeroed(layout), layout.size()) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        unsafe {
            let old = mi_usable_size(ptr);
            let p = mimalloc::MiMalloc.realloc(ptr, layout, size);
            if !p.is_null() {
                REQUESTED.fetch_sub(layout.size(), Relaxed);
                USABLE.fetch_sub(old, Relaxed);
            }
            self.record(p, size)
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe {
            REQUESTED.fetch_sub(layout.size(), Relaxed);
            USABLE.fetch_sub(mi_usable_size(ptr), Relaxed);
            mimalloc::MiMalloc.dealloc(ptr, layout);
        }
    }
}

impl Counted {
    unsafe fn record(&self, p: *mut u8, size: usize) -> *mut u8 {
        if !p.is_null() {
            REQUESTED.fetch_add(size, Relaxed);
            USABLE.fetch_add(unsafe { mi_usable_size(p) }, Relaxed);
        }
        p
    }
}

fn sample() {
    let requested = REQUESTED.load(Relaxed);
    let usable = USABLE.load(Relaxed);
    let (files, faces, bytes) = kui_native::system::snapshots();
    eprintln!(
        "MEM requested={requested} usable={usable} files={files} faces={faces} bytes={bytes}"
    );
}

fn memory_probe() -> bool {
    if let Ok(text) = std::env::var("PROBE_TEXT") {
        let repeat = std::env::var_os("PROBE_REPEAT").is_some();
        let started = std::time::Instant::now();
        let mut core = kui_native::system::new_core();
        eprintln!("CORE ns={}", started.elapsed().as_nanos());
        for pass in 0..2 {
            // Force the same run through shaping a second time. The new
            // size bypasses the paragraph cache while preserving the face.
            let mut size = 16.;
            let mut suffix = "";
            if pass == 1 {
                if repeat {
                    core.clear_shape_runs();
                    size = 17.;
                } else {
                    suffix = "2";
                }
            }
            let mut ui = core.frame(kui_core::Size::new(800., 600.), 2.);
            if !text.is_empty() {
                ui.text(&format!("{text}{suffix}"), kui_core::TextStyle::new(size));
            }
            ui.finish();
            eprintln!("FONTS {:?}", core.profile_fonts());
            sample();
        }
        std::io::stdin().read_line(&mut String::new()).unwrap();
        std::hint::black_box(core);
        return true;
    }
    std::thread::spawn(|| {
        for _ in std::io::stdin().lines() {
            sample();
        }
    });
    false
}
