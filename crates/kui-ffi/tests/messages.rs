//! Message constructors (F283): the former inline helpers and the direct
//! entry points produce the same maps, without the temporary boxed values.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ffi::{CStr, CString};

use kui_ffi::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Counts {
    alloc: usize,
    free: usize,
    realloc: usize,
}

thread_local! {
    // Thread-local so other tests and libtest itself cannot affect a count.
    static COUNTS: Cell<Option<Counts>> = const { Cell::new(None) };
}

struct Counting;

fn count(f: impl FnOnce(&mut Counts)) {
    let _ = COUNTS.try_with(|cell| {
        if let Some(mut counts) = cell.get() {
            f(&mut counts);
            cell.set(Some(counts));
        }
    });
}

// Forward every allocation unchanged; only count while this thread opts in.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(|c| c.alloc += 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(|c| c.alloc += 1);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(|c| c.free += 1);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(|c| c.realloc += 1);
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn measure<T>(f: impl FnOnce() -> T) -> (T, Counts) {
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            COUNTS.set(None);
        }
    }
    COUNTS.set(Some(Counts::default()));
    let stop = Stop;
    let result = f();
    let counts = COUNTS.get().unwrap();
    drop(stop);
    (result, counts)
}

struct Message(*mut KuiValue);

impl Drop for Message {
    fn drop(&mut self) {
        kui_value_free(self.0);
    }
}

fn ks(s: &str) -> KuiStr {
    KuiStr {
        ptr: s.as_ptr(),
        len: s.len(),
    }
}

fn cs(s: &CStr) -> KuiStr {
    KuiStr {
        ptr: s.to_bytes().as_ptr(),
        len: s.to_bytes().len(),
    }
}

fn old_msg(kind: &CStr) -> Message {
    let m = kui_value_map();
    kui_value_map_set(m, ks("kind"), kui_value_str(cs(kind)));
    Message(m)
}

fn old_msg_int(kind: &CStr, field: &CStr, n: i64) -> Message {
    let m = old_msg(kind);
    kui_value_map_set(m.0, cs(field), kui_value_int(n));
    m
}

#[derive(Debug, PartialEq)]
enum Scalar {
    Str(String),
    Int(i64),
}

fn string(s: KuiStr) -> String {
    // Every view here is borrowed from a live map whose strings are UTF-8.
    unsafe { std::str::from_utf8(std::slice::from_raw_parts(s.ptr, s.len)) }
        .unwrap()
        .to_owned()
}

fn entries(m: &Message) -> Vec<(String, Scalar)> {
    assert!(!m.0.is_null());
    (0..kui_value_len(m.0))
        .map(|i| {
            let mut key: KuiStr = unsafe { std::mem::zeroed() };
            let value = kui_value_entry(m.0, i, &mut key);
            let mut text: KuiStr = unsafe { std::mem::zeroed() };
            let mut n = 0;
            let scalar = if kui_value_as_str(value, &mut text) {
                Scalar::Str(string(text))
            } else {
                assert!(kui_value_as_int(value, &mut n));
                Scalar::Int(n)
            };
            (string(key), scalar)
        })
        .collect()
}

#[test]
fn direct_messages_match_the_inline_helpers_including_replacement_and_order() {
    // ASCII, Unicode, empty strings, malformed UTF-8 and a literal NUL
    // before more bytes: conversion and C-string semantics stay the same.
    let kinds: &[&CStr] = &[
        c"row",
        c"récolter",
        c"",
        c"bad\xff",
        CStr::from_bytes_until_nul(b"a\0ignored\0").unwrap(),
    ];
    let fields: &[&CStr] = &[c"line", c"行", c"", c"kind", c"bad\xfe"];
    for kind in kinds {
        assert_eq!(
            entries(&Message(kui_msg(kind.as_ptr()))),
            entries(&old_msg(kind))
        );
        for field in fields {
            for n in [i64::MIN, -1, 0, 42, i64::MAX] {
                let m = Message(kui_msg_int(kind.as_ptr(), field.as_ptr(), n));
                assert_eq!(entries(&m), entries(&old_msg_int(kind, field, n)));
                // Callers can still extend and replace fields afterwards.
                kui_value_map_set(m.0, ks("more"), kui_value_int(7));
                kui_value_map_set(m.0, ks("more"), kui_value_int(8));
                assert_eq!(entries(&m).last(), Some(&("more".into(), Scalar::Int(8))));
            }
        }
    }
}

#[test]
fn messages_own_their_strings_and_do_not_borrow_the_callers_buffers() {
    let kind = CString::new("pick").unwrap();
    let field = CString::new("row").unwrap();
    let m = Message(kui_msg_int(kind.as_ptr(), field.as_ptr(), 7));
    drop(kind);
    drop(field);
    assert_eq!(
        entries(&m),
        vec![
            ("kind".into(), Scalar::Str("pick".into())),
            ("row".into(), Scalar::Int(7)),
        ]
    );
}

#[test]
fn null_names_are_rejected_without_allocating() {
    let ((), counts) = measure(|| {
        assert!(kui_msg(std::ptr::null()).is_null());
        assert!(kui_msg_int(std::ptr::null(), c"row".as_ptr(), 7).is_null());
        assert!(kui_msg_int(c"pick".as_ptr(), std::ptr::null(), 7).is_null());
    });
    assert_eq!(counts, Counts::default());
}

#[test]
fn constructing_messages_eliminates_temporary_boxes_and_frees() {
    let (old, old_counts) = measure(|| old_msg_int(c"pick", c"row", 7));
    let (new, new_counts) = measure(|| Message(kui_msg_int(c"pick".as_ptr(), c"row".as_ptr(), 7)));
    assert_eq!(entries(&old), entries(&new));
    assert_eq!(
        old_counts,
        Counts {
            alloc: 7,
            free: 2,
            realloc: 0
        }
    );
    assert_eq!(
        new_counts,
        Counts {
            alloc: 5,
            free: 0,
            realloc: 0
        }
    );
    let (old, old_counts) = measure(|| old_msg(c"pick"));
    let (new, new_counts) = measure(|| Message(kui_msg(c"pick".as_ptr())));
    assert_eq!(entries(&old), entries(&new));
    assert_eq!(
        old_counts,
        Counts {
            alloc: 5,
            free: 1,
            realloc: 0
        }
    );
    assert_eq!(
        new_counts,
        Counts {
            alloc: 4,
            free: 0,
            realloc: 0
        }
    );
}

#[test]
fn replay_reuses_a_boxs_handler_and_message_buffers_without_allocating() {
    use kui_core::{Core, FillAnswer, NodeSpec, Size, Value};
    let mut core = Core::new();
    let body = |ui: &mut kui_core::Ui<'_>| {
        ui.leaf(NodeSpec::row().size(100.0, 20.0).on_click(Value::map([
            ("kind", Value::str("pick")),
            ("row", Value::Int(42)),
        ])));
    };
    let mut counts = Vec::new();
    for frame in 0..5 {
        // Begin/finish are deliberately outside the count: measure the
        // replay itself, not caches populated by layout and hit testing.
        let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
        let (answer, allocated) = measure(|| ui.memo("list", &Value::Null, body));
        assert_eq!(
            answer,
            if frame == 0 {
                FillAnswer::NotKept
            } else {
                FillAnswer::Replayed
            }
        );
        counts.push(allocated);
        ui.finish();
    }
    // First replay has no recycled handler yet: one box, one map, and
    // its three strings. Subsequent replays restore into that storage.
    assert_eq!(
        counts[1],
        Counts {
            alloc: 5,
            free: 0,
            realloc: 0
        }
    );
    assert_eq!(&counts[2..], &[Counts::default(); 3]);
}

#[test]
fn access_queries_only_copy_the_requested_data() {
    let ctx = kui_ctx_new();
    let mut spec: KuiSpec = unsafe { std::mem::zeroed() };
    spec.width = KuiSizing {
        tag: 2,
        value: 300.,
    };
    spec.label = ks("Doc");
    let text = "hello world\n".repeat(500);
    kui_frame_begin(ctx, 400., 300., 1.);
    let key = kui_text_edit(
        ctx,
        ks("doc"),
        ks(&text),
        std::ptr::null(),
        KUI_EDIT_MULTILINE,
        &spec,
    );
    kui_frame_finish(ctx);
    let mut nodes = [unsafe { std::mem::zeroed::<KuiAccessNode>() }; 4];
    let mut run: KuiAccessRun = unsafe { std::mem::zeroed() };
    kui_access_tree(ctx, nodes.as_mut_ptr(), nodes.len());
    let (_, tree) = measure(|| kui_access_tree(ctx, nodes.as_mut_ptr(), nodes.len()));
    let (n, count) = measure(|| kui_access_runs(ctx, key, std::ptr::null_mut(), 0));
    let (total, one) = measure(|| kui_access_runs(ctx, key, &mut run, 1));
    assert_eq!(total, n);
    assert!(n > 100);
    assert_eq!(string(run.text), "hello world\n");
    let mut all = vec![run; n];
    kui_access_runs(ctx, key, all.as_mut_ptr(), n);
    let (_, repeat) = measure(|| kui_access_runs(ctx, key, all.as_mut_ptr(), n));
    kui_ctx_free(ctx);
    assert_eq!(repeat.alloc + repeat.realloc, 0, "{repeat:?}");
    eprintln!("{n} runs, tree {tree:?}, count {count:?}, one {one:?}");
    assert_eq!(count.alloc + count.realloc, 0);
    assert_eq!(tree.alloc + tree.realloc, 0);
    assert!(one.alloc + one.realloc < 10);
}

#[path = "support/spec_rows.rs"]
mod spec_rows;

#[test]
fn warm_spec_rows_reuse_boxes_names_keyframes_and_transformed_hits() {
    use spec_rows::{Rows, Shape};
    let mut clean = true;
    for (name, shape, memo, keyframes) in [
        ("plain", Shape::Box, false, false),
        ("boxes", Shape::Box, true, false),
        ("images", Shape::Image, true, false),
        ("keyframes", Shape::Box, true, true),
    ] {
        let rows = Rows::new(shape, keyframes);
        rows.warm(memo);
        for _ in 0..3 {
            let (_, begin) = measure(|| rows.begin());
            let (answer, build) = measure(|| rows.build(memo));
            let (_, finish) = measure(|| rows.finish());
            assert_eq!(answer, i32::from(!memo));
            // Report every case when running this fixture against older code.
            eprintln!("{name}: begin {begin:?}, build {build:?}, finish {finish:?}");
            clean &= [begin, build, finish] == [Counts::default(); 3];
        }
    }
    assert!(clean, "warm rows should allocate and free nothing");
}
