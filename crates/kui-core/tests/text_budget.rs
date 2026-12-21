//! The byte budget on the shaped-text cache (backlog C16).
//!
//! Every text a frame draws is shaped once and cached; the cache used to
//! empty only on a 300-frame clock, so a view streaming new text — a
//! terminal, a tailed log — held five seconds of everything it showed,
//! which measured 3.6 GB resident. Now it holds a budget: past it the
//! least recently drawn entries go, and what the last frame drew never
//! does. The allocator below counts live bytes so the budget is checked
//! against what the process actually holds, not against the estimate the
//! core charges itself.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use kui_core::{Color, Core, DEFAULT_TEXT_CACHE_BYTES, NodeSpec, QuadKind, Size, TextStyle};

struct Counting;
static REQUESTS: AtomicUsize = AtomicUsize::new(0);
static REQUESTED_BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        REQUESTS.fetch_add(1, Ordering::Relaxed);
        REQUESTED_BYTES.fetch_add(l.size(), Ordering::Relaxed);
        LIVE.fetch_add(l.size(), Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// The allocator counts the whole process, and the harness runs tests in
/// parallel: every test here holds this so a neighbour's frames are not
/// in its delta.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// A line of `cols` printable ASCII characters unique to (row, salt).
fn line(row: usize, salt: usize, cols: usize) -> String {
    let mut x = (row as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (salt as u64).wrapping_mul(0xD1B5_4A32_D192_ED03)
        | 1;
    let mut s = String::with_capacity(cols);
    while s.len() < cols {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.push((b' ' + (x % 95) as u8) as char);
    }
    s
}

/// One frame of `rows` lines, all new for this `salt`; returns the glyph
/// quads it emitted.
fn stream_frame(core: &mut Core, salt: usize, rows: usize, cols: usize) -> usize {
    stream_with_style(
        core,
        salt,
        rows,
        cols,
        TextStyle::new(13.0).mono().line_height(18.0),
    )
}

fn stream_with_style(
    core: &mut Core,
    salt: usize,
    rows: usize,
    cols: usize,
    style: TextStyle,
) -> usize {
    let mut ui = core.frame(Size::new(1920.0, 1080.0), 2.0);
    ui.configure_root(NodeSpec::column().fill().bg(Color::rgb8(0, 0, 0)));
    for r in 0..rows {
        let t = line(r, salt, cols);
        ui.text_in(NodeSpec::row().height(18.0), &t, style);
    }
    ui.finish();
    let (dl, _) = core.output();
    dl.quads
        .iter()
        .filter(|q| matches!(q.kind, QuadKind::GlyphMask | QuadKind::GlyphColor))
        .count()
}

#[test]
fn the_default_budget_is_what_the_constant_says() {
    let _serial = serial();
    let core = Core::new();
    assert_eq!(core.text_cache_budget(), DEFAULT_TEXT_CACHE_BYTES);
    assert_eq!(core.text_cache_bytes(), 0);
    assert_eq!(core.text_cache_len(), 0);
}

/// Streaming new lines every frame under a small budget: the cache
/// settles at the budget instead of growing with the frames, and the
/// process's live bytes settle with it.
#[test]
fn a_stream_of_new_text_settles_at_the_budget() {
    let _serial = serial();
    let budget = 2 << 20;
    let mut core = Core::new();
    core.set_text_cache_budget(budget);
    // Warm the fonts and the atlas so they are not in the delta.
    stream_frame(&mut core, 0, 50, 40);
    let mut peak_estimate = 0;
    let mut peak_live = 0;
    let base_live = live();
    for salt in 1..=80 {
        stream_frame(&mut core, salt, 50, 40);
        peak_estimate = peak_estimate.max(core.text_cache_bytes());
        peak_live = peak_live.max(live().saturating_sub(base_live));
    }
    // 80 frames × 50 lines × ~22 KB would be ~88 MB with no budget.
    assert!(
        peak_estimate <= budget + 50 * 40 * 1024,
        "the estimate never runs more than one frame's worth past the budget: {peak_estimate}"
    );
    assert!(
        peak_live < 4 * budget,
        "live bytes track the budget rather than the frames: {peak_live} B over the base"
    );
    // Eviction runs at the start of a frame, so a frame that draws nothing
    // new leaves the cache at or under its line.
    stream_frame(&mut core, 80, 50, 40);
    assert!(core.text_cache_bytes() <= budget);
}

/// The estimate the budget is charged against tracks what the allocator
/// sees: within a factor that makes "64 MB" mean tens of megabytes and not
/// hundreds.
#[test]
fn the_estimate_tracks_the_allocator() {
    let _serial = serial();
    let regular = TextStyle::new(13.0).mono().line_height(18.0);
    for style in [regular, regular.nowrap()] {
        let mut core = Core::new();
        stream_with_style(&mut core, 0, 50, 200, style);
        let b0 = live();
        let e0 = core.text_cache_bytes();
        for salt in 1..=4 {
            stream_with_style(&mut core, salt, 50, 200, style);
        }
        let measured = live() - b0;
        let estimated = core.text_cache_bytes() - e0;
        let ratio = estimated as f64 / measured as f64;
        assert!(
            (0.7..=1.6).contains(&ratio),
            "estimate {estimated} B against {measured} B live: ratio {ratio:.2}"
        );
    }
}

/// The promise the budget must not break: what the last frame drew is
/// never evicted, however small the budget — a screenful that does not
/// fit the budget is kept whole and re-shapes nothing.
#[test]
fn what_the_last_frame_drew_is_never_evicted() {
    let _serial = serial();
    let mut core = Core::new();
    core.set_text_cache_budget(1);
    let first = stream_frame(&mut core, 0, 30, 40);
    assert!(first > 0);
    for _ in 0..10 {
        let again = stream_frame(&mut core, 0, 30, 40);
        assert_eq!(again, first, "every line still draws");
        assert_eq!(core.text_cache_len(), 30, "and every line is still cached");
    }
    assert!(core.text_cache_bytes() > 1, "over budget, by design");
}

/// The other direction: entries the last frame did not draw are what goes,
/// oldest first.
#[test]
fn the_least_recently_drawn_goes_first() {
    let _serial = serial();
    let mut core = Core::new();
    core.set_text_cache_budget(1);
    stream_frame(&mut core, 1, 20, 40);
    stream_frame(&mut core, 2, 20, 40);
    // Frame 3 draws set 2 again: set 1 is now the older of the two.
    stream_frame(&mut core, 2, 20, 40);
    // Frame 4 draws set 3; at its start set 1 (last drawn two frames
    // ago) is evictable and set 2 (drawn last frame) is not.
    stream_frame(&mut core, 3, 20, 40);
    assert_eq!(
        core.text_cache_len(),
        40,
        "set 2 kept, set 1 gone, set 3 added"
    );
}

/// The clock still empties an idle cache: a text shown once and never
/// again is gone after the eviction window, budget or no budget.
#[test]
fn an_idle_cache_still_empties_on_the_clock() {
    let _serial = serial();
    let mut core = Core::new();
    stream_frame(&mut core, 0, 10, 40);
    assert_eq!(core.text_cache_len(), 10);
    for _ in 0..600 {
        let mut ui = core.frame(Size::new(100.0, 100.0), 1.0);
        ui.configure_root(NodeSpec::column().fill());
        ui.finish();
    }
    assert_eq!(core.text_cache_len(), 0);
    assert_eq!(core.text_cache_bytes(), 0);
}

#[test]
fn deferred_cleanup_waits_until_after_render_and_still_expires_unused_text() {
    let _serial = serial();
    let mut core = Core::new();
    core.set_text_maintenance_after_render(true);
    stream_frame(&mut core, 0, 10, 40);
    core.finish_text_maintenance();
    for frame in 2..=480 {
        let mut ui = core.frame(Size::new(100.0, 100.0), 2.0);
        ui.configure_root(NodeSpec::column().fill());
        ui.finish();
        if frame < 480 {
            core.finish_text_maintenance();
        }
    }
    assert_eq!(
        core.text_cache_len(),
        10,
        "the sweep does not block submission"
    );
    core.finish_text_maintenance();
    assert_eq!(core.text_cache_len(), 0);
    assert_eq!(core.text_cache_bytes(), 0);
    core.finish_text_maintenance(); // Idempotent for this frame.
}

#[test]
fn a_host_that_misses_deferred_cleanup_is_bounded_by_the_next_frame() {
    let _serial = serial();
    let mut core = Core::new();
    core.set_text_maintenance_after_render(true);
    stream_frame(&mut core, 0, 10, 40);
    for _ in 0..600 {
        let mut ui = core.frame(Size::new(100.0, 100.0), 2.0);
        ui.configure_root(NodeSpec::column().fill());
        ui.finish();
    }
    assert_eq!(core.text_cache_len(), 0);
    assert_eq!(core.text_cache_bytes(), 0);
}

#[test]
fn editing_one_line_reuses_the_other_access_runs() {
    use kui_core::{EditOptions, InputEvent};
    let _guard = serial();
    let text = "one two three four\n".repeat(500);
    let mut core = Core::new();
    let frame = |core: &mut Core| {
        let mut ui = core.frame(Size::new(800., 600.), 1.);
        ui.configure_root(NodeSpec::column().fill().scroll_y());
        let key = ui.text_edit(
            "doc",
            &text,
            &EditOptions {
                multiline: true,
                autofocus: true,
                ..Default::default()
            },
            NodeSpec::column().grow_width(),
        );
        ui.finish();
        key
    };
    let key = frame(&mut core);
    assert!(core.access_tree().get(key).unwrap().runs.len() >= 500);
    core.handle_input(InputEvent::Commit("a".into()));
    frame(&mut core);
    let before = REQUESTS.load(Ordering::Relaxed);
    let runs = &core.access_tree().get(key).unwrap().runs;
    let requests = REQUESTS.load(Ordering::Relaxed) - before;
    assert!(
        requests < runs.len(),
        "{requests} allocations for {} runs",
        runs.len()
    );
}

/// An editor measures both edges of the caret cell, then draws the row
/// with syntax highlighting. Every keystroke changes all three cache keys.
/// Count allocation traffic including replacement buffers on growth.
#[test]
fn typing_into_a_highlighted_row_bounds_requested_bytes() {
    let bytes = highlighted_edit_bytes(false);
    assert!(bytes < 100_000, "{bytes} bytes per edit");
}

/// Both caret queries and paint share a single rich layout in Kawoosh.
#[test]
fn typing_with_shared_caret_layout_bounds_requested_bytes() {
    let bytes = highlighted_edit_bytes(true);
    assert!(bytes < 10_000, "{bytes} bytes per edit");
}

fn highlighted_edit_bytes(shared: bool) -> usize {
    use kui_core::text::Span;
    let _guard = serial();
    let mut core = Core::new();
    let mut prefix = "a".repeat(128);
    let mut row = String::with_capacity(256);
    let mut frame = |prefix: &str| {
        row.clear();
        row.push_str(prefix);
        row.push_str("pub fn double(x: usize) -> usize { x * 2 }");
        let style = TextStyle::new(14.0).mono().nowrap();
        let mut ui = core.frame(Size::new(2400., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        let spans = [
            Span::new(prefix),
            Span::new("pub fn").color(Color::rgb8(180, 80, 40)),
            Span::new(&row[prefix.len() + 6..]),
        ];
        let mut edge = |offset| {
            if shared {
                ui.caret_in_rich_text(&spans, &style, None, offset)
                    .unwrap()
                    .x
            } else {
                ui.measure_text(&row[..offset], &style, None).width
            }
        };
        let left = edge(prefix.len());
        assert!(edge(prefix.len() + 1) > left);
        ui.rich_text(&spans, style);
        ui.finish();
        assert!(core.output().0.quads.len() >= prefix.len());
    };
    for _ in 0..8 {
        frame(&prefix);
        prefix.push('a');
    }
    let before = REQUESTED_BYTES.load(Ordering::Relaxed);
    for _ in 0..32 {
        frame(&prefix);
        prefix.push('a');
    }
    (REQUESTED_BYTES.load(Ordering::Relaxed) - before) / 32
}

/// Moving a style boundary well beyond the visible text rekeys the
/// whole line. Only the chunks that need shaping should collect spans.
#[test]
fn hashing_offscreen_rich_chunks_does_not_allocate_per_chunk() {
    use kui_core::text::Span;
    let _guard = serial();
    let mut core = Core::new();
    let text = "some text ".repeat(16_000);
    let style = TextStyle::new(14.).mono().nowrap();
    let mut measure = |at| {
        core.measure_rich_text(
            &[
                Span::new(&text[..at]),
                Span::new(&text[at..]).color(Color::rgb8(180, 80, 40)),
            ],
            &style,
            None,
        )
    };
    let first = measure(80_000);
    let before = REQUESTS.load(Ordering::Relaxed);
    let second = measure(80_001);
    let requests = REQUESTS.load(Ordering::Relaxed) - before;
    assert_eq!(first.width, second.width);
    assert!(requests < 48, "{requests} requests to rekey a long line");
}

#[test]
fn rolling_caret_rows_keep_recent_undo_and_release_their_budget() {
    let _guard = serial();
    let mut core = Core::new();
    let style = TextStyle::new(14.).mono().nowrap();
    let text = "x".repeat(512);
    let frame = |core: &mut Core, n| {
        let mut ui = core.frame(Size::new(4800., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        ui.text(&text[..n], style);
        let caret = ui.caret_in_text(&text[..n], &style, None, n).unwrap();
        ui.finish();
        caret
    };
    let mut seen = Vec::new();
    for n in (128..=512).rev().step_by(4) {
        seen.push((n, frame(&mut core, n)));
    }
    assert_eq!(core.text_cache_len(), 4);
    // The backing vectors still have room for their longest version.
    assert!(core.text_cache_bytes() >= 4 * 500 * 100);
    let charge = core.text_cache_bytes();
    for &(n, caret) in seen.iter().rev().take(4) {
        assert_eq!(frame(&mut core, n), caret);
        assert_eq!(core.text_cache_bytes(), charge, "undo should hit");
    }
    core.set_text_cache_budget(1);
    for _ in 0..2 {
        core.frame(Size::new(4800., 100.), 1.).finish();
    }
    assert_eq!(core.text_cache_bytes(), 0);
    assert_eq!(core.text_cache_len(), 0);
    assert_eq!(frame(&mut core, 128), seen.last().unwrap().1);
}

#[test]
fn returning_to_an_older_edit_keeps_the_redo_path_hot() {
    let _guard = serial();
    let mut core = Core::new();
    let style = TextStyle::new(14.).mono().nowrap();
    let text = "a".repeat(200);
    let mut visit = |n| {
        let mut ui = core.frame(Size::new(2400., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        ui.text(&text[..n], style);
        let caret = ui.caret_in_text(&text[..n], &style, None, n).unwrap();
        ui.finish();
        caret
    };
    let positions: Vec<_> = (128..=192).map(&mut visit).collect();
    for n in (160..192).rev() {
        assert_eq!(visit(n), positions[n - 128]);
    }
    let before = REQUESTED_BYTES.load(Ordering::Relaxed);
    for n in 161..=192 {
        assert_eq!(visit(n), positions[n - 128]);
    }
    let bytes = REQUESTED_BYTES.load(Ordering::Relaxed) - before;
    assert!(bytes < 8_192, "{bytes} bytes for redo");
}

#[test]
fn scrolling_keeps_the_visible_rows_and_a_short_return_path() {
    let _guard = serial();
    let mut core = Core::new();
    let rows: Vec<_> = (0..480).map(|r| line(r, 42, 112)).collect();
    let frame = |c: &mut Core, start: usize| {
        let mut ui = c.frame(Size::new(1200., 720.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        for row in &rows[start..start + 40] {
            ui.text_in(NodeSpec::row().height(16.), row, TextStyle::new(12.));
        }
        ui.finish();
        assert!(!c.output().0.quads.is_empty());
    };
    frame(&mut core, 0);
    let base = live();
    for start in 1..=400 {
        frame(&mut core, start);
    }
    let cached = core.text_cache_len();
    assert!((40..=64).contains(&cached), "{cached} layouts for 40 rows");
    assert!(live().saturating_sub(base) < 4 << 20);
    // A small reversal should not have to reshape any rows.
    let before = REQUESTED_BYTES.load(Ordering::Relaxed);
    for start in (394..400).rev() {
        frame(&mut core, start);
    }
    let requested = REQUESTED_BYTES.load(Ordering::Relaxed) - before;
    assert!(requested < 32 << 10, "{requested} bytes on reversal");
}

#[test]
fn a_single_shift_and_revisited_rows_keep_the_normal_history() {
    let _guard = serial();
    let mut core = Core::new();
    let frame = |c: &mut Core, content: &[&str]| {
        let mut ui = c.frame(Size::new(520., 240.), 1.);
        for text in content {
            ui.text(text, TextStyle::new(12.));
        }
        ui.finish();
    };
    frame(&mut core, &["stationary", "returns", "scrolls away"]);
    frame(
        &mut core,
        &["heading", "stationary", "returns", "scrolls away"],
    );
    frame(
        &mut core,
        &["heading", "stationary", "extra", "returns", "scrolls away"],
    );
    frame(&mut core, &[]);
    frame(&mut core, &["returns"]);
    for _ in 0..32 {
        frame(&mut core, &[]);
    }
    // Only the row that kept moving and did not return should expire.
    assert_eq!(core.text_cache_len(), 4);
    frame(&mut core, &["heading", "stationary", "extra", "returns"]);
    assert_eq!(core.text_cache_len(), 4);
}

#[test]
fn changing_labels_reuse_storage_without_losing_recent_layouts() {
    let _guard = serial();
    let mut core = Core::new();
    let frame = |core: &mut Core, n: usize| {
        let mut ui = core.frame(Size::new(800., 500.), 2.);
        ui.configure_root(NodeSpec::column().fill());
        for row in 0..20 {
            let label = format!("Upload {row:02} — processed {n:06} records");
            ui.text_in(NodeSpec::row().height(20.), &label, TextStyle::new(14.));
        }
        ui.finish();
        core.output().0.quads.len()
    };
    let first = frame(&mut core, 0);
    assert!(first > 0);
    let warm = live();
    for n in 1..200 {
        assert!(frame(&mut core, n) > 0);
    }
    assert!(live().saturating_sub(warm) < 8 << 20);
    let charge = core.text_cache_bytes();
    let entries = core.text_cache_len();
    assert!(
        entries <= 20 * 2,
        "{entries} layouts for 20 changing labels"
    );
    for n in (198..200).rev() {
        frame(&mut core, n);
        assert_eq!(core.text_cache_bytes(), charge);
        assert_eq!(core.text_cache_len(), entries);
    }
    // An unseen value revisited after the short history gets another
    // chance in the normal cache, even after a long stream.
    assert_eq!(frame(&mut core, 0), first);
    assert!(core.text_cache_len() > entries);
}

#[test]
fn sampled_counters_reuse_layouts_across_pauses_and_digit_carries() {
    let _guard = serial();
    let mut core = Core::new();
    let mut frame = |n: u32| {
        let mut ui = core.frame(Size::new(480., 80.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        ui.text(&format!("{}", 980 + n / 4), TextStyle::new(14.));
        ui.text(&format!("Count {:06}", n / 3), TextStyle::new(14.));
        ui.finish();
        core.text_cache_len()
    };
    for n in 0..241 {
        assert!(frame(n) <= 4, "frame {n}");
    }
    // Frame 240 changed both labels. The previous pair must still be hot.
    assert_eq!(frame(239), 4);
}

#[test]
fn independent_counters_can_pass_through_the_same_values() {
    let _guard = serial();
    let mut core = Core::new();
    for n in 0..300 {
        let mut ui = core.frame(Size::new(480., 80.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        for offset in [0, 11, 22] {
            ui.text(&format!("{}", 990 + offset + n / 2), TextStyle::new(14.));
        }
        ui.finish();
        assert!(core.text_cache_len() <= 6, "frame {n}");
    }
}

#[test]
fn short_labels_with_caret_queries_keep_the_undo_window() {
    let _guard = serial();
    let mut core = Core::new();
    let style = TextStyle::new(14.).mono().nowrap();
    let frame = |core: &mut Core, n| {
        let mut ui = core.frame(Size::new(480., 80.), 1.);
        let text = format!("input {n:03}");
        ui.text(&text, style);
        let caret = ui.caret_in_text(&text, &style, None, text.len()).unwrap();
        ui.finish();
        caret
    };
    let seen: Vec<_> = (0..20).map(|n| frame(&mut core, n)).collect();
    assert_eq!(core.text_cache_len(), 4);
    for n in (16..20).rev() {
        assert_eq!(frame(&mut core, n), seen[n]);
        assert_eq!(core.text_cache_len(), 4);
    }
}

#[test]
fn cyclic_labels_longer_than_the_recent_history_stay_hot() {
    let _guard = serial();
    let mut core = Core::new();
    let mut cycle = || {
        for n in 0..12 {
            let mut ui = core.frame(Size::new(480., 80.), 1.);
            ui.configure_root(NodeSpec::column().fill());
            ui.text(&format!("Animation phase {n:02}"), TextStyle::new(14.));
            ui.finish();
        }
    };
    cycle();
    cycle();
    let before = REQUESTED_BYTES.load(Ordering::Relaxed);
    cycle();
    let bytes = REQUESTED_BYTES.load(Ordering::Relaxed) - before;
    assert_eq!(core.text_cache_len(), 12);
    assert!(bytes < 8_192, "{bytes} bytes replaying a cycle");
}
