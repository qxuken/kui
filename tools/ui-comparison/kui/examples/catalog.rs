//! Rust allocations retained after creating a session, before opening a window.
//! Run once per process. Excludes allocator rounding, mmap and non-Rust frameworks.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

struct Counter;
#[global_allocator]
static ALLOCATOR: Counter = Counter;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static SMALL: AtomicIsize = AtomicIsize::new(0);
static BYTES: AtomicIsize = AtomicIsize::new(0);
static REQUESTS: AtomicIsize = AtomicIsize::new(0);

fn snapshot() -> [isize; 4] {
    [&LIVE, &SMALL, &BYTES, &REQUESTS].map(|n| n.load(Relaxed))
}

// SAFETY: use the system allocator with the original layout. The counters
// perform only non-allocating atomic operations and do not touch the data.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(1, Relaxed);
            REQUESTS.fetch_add(1, Relaxed);
            BYTES.fetch_add(layout.size() as isize, Relaxed);
            if layout.size() <= 64 {
                SMALL.fetch_add(1, Relaxed);
            }
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(1, Relaxed);
        BYTES.fetch_sub(layout.size() as isize, Relaxed);
        if layout.size() <= 64 {
            SMALL.fetch_sub(1, Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn main() {
    let before = snapshot();
    let session = kui_native::system::new_session();
    // Give low-priority font preparations a chance to finish. The counts
    // are a sample, and can vary if a worker is still active.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let after = snapshot();
    let [live, small, bytes, requests] = std::array::from_fn(|i| after[i] - before[i]);
    let mut core = kui_native::system::core_in(&session);
    let families = core.system_font_families().len();
    let changes = core.reload_system_fonts();
    println!("{live},{small},{bytes},{requests},{families},{changes}");
}
