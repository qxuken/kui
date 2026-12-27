# Application and frame audit

14 December 2026 · Apple M3 Pro · Metal · macOS · 36 GB · [Kui baseline](https://github.com/qxuken/kui/tree/f3fccf7b)

The largest gains came from reusing accessibility buffers and avoiding redundant writes to image uniforms. An edit plus an accessibility snapshot of 10,000 lines fell from 17.01 to 8.96 ms. This still exceeds a 120 Hz frame interval of 8.33 ms. Submitting 1,000 distinct textures with mapped buffers fell from 4.21 to 0.75 ms. These workloads isolate costs that ordinary app frames may never pay.

Carnet validated every edit. Kawoosh's original 3–8 µs slowdown shrank on rebuilding. After the rich-text cache fix, median scrolling, resizing and typing times beat the baseline in all eight matched blocks. Its much larger pauses after destructive edits occurred while waiting for syntax results.

The first recordings use each app's pinned release. The initial comparisons use the same app sources linked against Kui `f3fccf7b` and the original audit patch. Both apps ran from disposable source snapshots with isolated home and data directories, release builds, Rust 1.100.0, 16 codegen units and LTO off. The standalone Kui workloads use Rust 1.99.1. All timing tables use wall time. The app input is synthetic.

The initial recordings predate the review fixes for rich-text keys, right-to-left editing, and [animation visibility](../crates/kui-core/tests/cycle_culled.rs). Kawoosh and the standalone Core workloads were measured again with the reviewed code. Carnet and the renderer tables retain the initial measurements.

## Application measurements

### Carnet

Carnet `4e1c333` pins alpha.87. Its native performance driver opened a 15,847-byte Markdown note with 20 section headings, paragraphs and 20 ten-row tables in window mode at 1100 × 740 logical pixels, scale 2. The display reported 120 Hz. Each active phase ran for three seconds after warmup. The driver dispatched one scroll or one commit/backspace per admitted frame. It validated the resulting edits. There was no assistive listener.

Elapsed frame work includes input, view construction, layout, encoding, submission and maintenance. Intervals between frame starts also include scheduling. A physical presentation measurement would need a separate display trace.

Numbers are p50 / p95 / p99 in milliseconds. Peak RSS in MiB comes from sampling the process every 200 ms. “First” is the first recorded frame start in ms, relative to the driver clock. Process launch and shader caches can vary between runs.

| Build and input | First | Scroll work | Typing work | Validated edits | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Pin, cell | 687 | 1.579 / 2.792 / 3.210 | 1.679 / 2.898 / 3.030 | 358 | 127.4 |
| Before, cell 1 | 184 | 0.998 / 2.363 / 2.618 | 1.640 / 2.699 / 3.132 | 352 | 127.9 |
| After, cell 1 | 226 | 0.908 / 1.092 / 1.248 | 0.956 / 1.104 / 1.226 | 359 | 127.0 |
| Before, cell 2 | 276 | 0.936 / 1.087 / 1.202 | 0.985 / 1.112 / 1.206 | 359 | 127.8 |
| After, cell 2 | 233 | 0.906 / 1.061 / 1.124 | 0.963 / 1.117 / 1.202 | 361 | 127.3 |
| Before, prose | 218 | 1.506 / 2.671 / 2.882 | 1.483 / 2.647 / 3.011 | 354 | 139.1 |
| After, prose | 233 | 0.993 / 1.129 / 1.256 | 1.053 / 1.208 / 1.553 | 360 | 140.2 |

The second cell comparison ran back to back. The base build itself varied by 0.655 ms between typing medians, dwarfing the paired difference of 0.022 ms. The paired typing intervals were 8.334 / 8.410 / 8.507 ms before and 8.335 / 8.414 / 8.779 ms after. Median view, layout and render submission times changed from 0.615 / 0.168 / 0.148 to 0.605 / 0.166 / 0.141 ms. The single prose comparison has the same timing caveat. All 1,080 edits in the three patched runs validated.

The pin, baseline and patch each reported one steady frame over the 3.5-second idle window. Their idle run peaks were 126.1, 126.3 and 125.8 MiB. The patched process CPU clock held at 1.43 seconds for the last two seconds of polling. The idle test exercises a quiet document, separate from the offscreen animation regression.

### Kawoosh

Kawoosh `c61d5940` pins alpha.88. The Rust fixture contains 10,000 short functions, 558,890 bytes and 10,001 lines. The headless driver used a 1100 × 760 viewport, bundled fonts, Lua, an isolated store and 12 warmup frames. Each process drew 1,000 steady frames, scrolled 250 times with alternating half pages, resized 200 times between widths 1100 and 1180, typed 250 characters, waited for syntax and drew 250 times, then drew another 1,000 steady frames. These are forced headless frames. They cannot establish native idle power, physical frame pacing or GPU time.

The pinned release gave 0.333 ms steady, 0.599 scrolling, 0.355 resizing and 0.356 typing at p50. Initial four-process comparisons showed 0.299 → 0.309 ms scrolling and 0.302 → 0.313 resizing. Different temporary directory names affected byte counts. To check this, six additional pairs used equal-length paths with alternating order. The table reports the median of their process-level p50 / p95 / p99 values in ms. Counts and requested bytes are per frame on the driving thread and matched on both builds.

| Phase | Before | After | Allocations | Bytes | Quads |
| --- | ---: | ---: | ---: | ---: | ---: |
| Steady | 0.284 / 0.310 / 0.382 | 0.289 / 0.325 / 0.386 | 2,712 | 674,362 | 2,296 |
| Scroll | 0.286 / 0.310 / 0.323 | 0.294 / 0.319 / 0.345 | 2,846 | 680,450 | 2,297 |
| Resize | 0.293 / 0.316 / 0.350 | 0.299 / 0.326 / 0.369 | 2,749 | 677,678 | 2,301 |
| Type | 0.289 / 0.318 / 0.341 | 0.296 / 0.325 / 0.357 | 2,839 | 680,493 | 2,306 |
| Syntax and frame | 0.283 / 0.306 / 0.322 | 0.287 / 0.316 / 0.354 | 2,718 | 674,565 | 2,306 |
| Steady after edits | 0.270 / 0.293 / 0.309 | 0.273 / 0.299 / 0.331 | 2,651 | 662,397 | 1,748 |

The 3–8 µs increase in median times persisted. End-of-probe profiling showed 244 → 252.5 µs building the app view, including 145 → 147 µs constructing editor rows. Layout was 11 µs on both builds and emission was 17 → 17.5 µs. These overlapping spans localize the difference to view construction at the sample point. They do not establish a cause. The probe never submits GPU work. First frame including application and font setup took 85.1 → 88.1 ms at the median. Peak RSS ranged from 96.5–98.2 MiB before and 96.4–98.4 MiB after. The short runs cannot rule out long-term growth.

#### Kawoosh recheck

A separate instrumented build recorded no calls to access-tree construction, C snapshot reads, cycle visibility or GPU preparation. The 250 scroll frames averaged 34 rich-text keys covering 741 spans. The syntax phase included an extra edit outside each timed interval. Instrumentation counts cover both operations. The counters were removed for all timings.

The old key fed short spans and their attributes into a continuous byte stream. A literal sequence of NULs could stand in for an entire set of default attributes. The [regression test](../crates/kui-core/tests/text_hit.rs) reproduced a lookup returning `ab` for a longer literal. The key now includes each span's byte length and mixes the fixed fields a word at a time. Public widget keys are unchanged.

We rebuilt four variants at the same paths, then ran eight blocks of four fresh processes. Each variant occupied each position twice. The home directory names were equal in length. “Original” is the patch that showed the slowdown, “Key” adds only the rich-text change to that patch, and “Reviewed” includes all fixes. Values are medians of process-level p50 / p95 / p99 in milliseconds.

| Phase | Baseline | Original | Key | Reviewed |
| --- | ---: | ---: | ---: | ---: |
| Steady | 0.293 / 0.333 / 0.460 | 0.291 / 0.321 / 0.461 | 0.269 / 0.320 / 0.658 | 0.270 / 0.335 / 0.642 |
| Scroll | 0.298 / 0.326 / 0.389 | 0.298 / 0.317 / 0.355 | 0.269 / 0.291 / 0.340 | 0.274 / 0.293 / 0.312 |
| Resize | 0.301 / 0.326 / 0.380 | 0.304 / 0.358 / 0.458 | 0.272 / 0.295 / 0.358 | 0.276 / 0.312 / 0.360 |
| Type | 0.301 / 0.377 / 0.454 | 0.302 / 0.328 / 0.420 | 0.271 / 0.292 / 0.325 | 0.276 / 0.308 / 0.351 |
| Syntax and frame | 0.297 / 0.393 / 0.785 | 0.297 / 0.344 / 0.423 | 0.269 / 0.292 / 0.377 | 0.271 / 0.312 / 0.395 |
| Steady after edits | 0.282 / 0.328 / 0.424 | 0.281 / 0.302 / 0.347 | 0.254 / 0.278 / 0.341 | 0.256 / 0.279 / 0.354 |

In matched blocks the original patch added a median 0.9 / 2.9 / 1.1 µs for scroll / resize / type. The smaller, variable difference and the absence of calls to the changed paths leave its cause unresolved. One original scroll run was 491 µs slower than its control. All runs are included. The key change alone saved 30.3 / 34.5 / 29.0 µs against the original patch. The reviewed build saved 25.1 / 23.4 / 22.4 µs against baseline. These are medians of paired differences, which can differ from subtracting the table columns. The reviewed build had a lower p50 in all 48 comparisons across six phases and eight blocks. Median requests, bytes and quads matched across variants within each phase. Peak RSS ranged from 96.5–100.0 MiB on baseline and 96.8–99.9 MiB after review.

The initial steady p99 rose from 0.460 to 0.642 ms. Twelve additional pairs in alternating order reversed that result to 0.536 → 0.402 ms, with steady p50 of 0.293 → 0.265 ms. First frame including startup was 90.8 → 98.6 ms in the eight blocks and 87.5 → 90.7 ms in the follow-up. The reviewed process started slower in 13 of 20 pairs, with a median paired increase of 4.2 ms and differences ranging from −28.9 to +28.4 ms. Treat startup as an open measurement. The probe includes font loading and application setup in that interval.

See the [startup follow-up](startup-performance.md) for the separate launch timings and font-loading changes.

#### Syntax outliers

Kawoosh's `keystroke_cost` measures the initial key and then combines waiting for the syntax worker with a second frame. The ten-key mean for single-cursor insertion was 0.32 ms on the pin, 0.31 and 0.36 before, and 0.30 on both patched runs. The syntax tab displayed 140,001 rows. Deleting with five cursors cost 814 and 726 ms in the combined phase before and 1,085 and 689 ms after. The high variance warranted splitting that phase in the disposable driver.

| Deletion case | Wait 1, ms | Frame 1, ms | Wait 2, ms | Frame 2, ms | Control wait, ms | Control frame, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Syntax tab | 368.09 | 2.91 | 349.60 | 2.07 | 6.31 | 0.58 |
| Five cursors | 1,083.79 | 1.14 | 688.46 | 0.70 | 6.50 | 0.32 |

The control kept the same line count and keystrokes. It replaced the first six function declarations with long macro invocations so deleting identifier characters preserved the Rust grammar. The result points to the syntax worker's response to malformed input. The wait helper polls every 5 ms and includes applying results. Profiling the parser separately would be needed to assign time to individual parser operations. No Kawoosh source changes are part of this patch.

## Core and input

Run `cargo xtask audit-cost` from the checkout root. For an older compatible checkout, copy the [probe](../scripts/audit-cost.rs) and [xtask crate](../xtask), add the workspace member and Cargo alias from .cargo/config.toml, then run `cargo check -p xtask` once to update the lockfile. Give each checkout a separate target directory so Cargo rebuilds the intended sources. Eight warmup iterations precede 101 samples in each process. The allocator counts driving-thread allocation and reallocation requests including the full requested size of a reallocation. Live memory and bytes requested measure different things.

The initial comparison below gives the median of five process-level p50 / p95 / p99 values in µs. The two builds ran in alternating blocks. The last two columns show allocation requests and requested bytes. A single value was unchanged.

| Workload | Before | After | Requests | Bytes |
| --- | ---: | ---: | ---: | ---: |
| Plain grid | 791 / 1,079 / 1,565 | 777 / 1,014 / 1,042 | 0 | 0 |
| String click | 1,660 / 2,003 / 2,084 | 1,629 / 1,951 / 2,023 | 20,000 | 1,080,000 |
| Numeric click | 1,379 / 1,711 / 1,787 | 1,409 / 1,780 / 1,867 | 10,000 | 1,040,000 |
| Pointer move | 0.375 / 0.500 / 0.584 | 0.375 / 0.459 / 0.500 | 0 | 0 |
| Labels | 1,048 / 1,365 / 1,412 | 1,053 / 1,388 / 1,646 | 0 | 0 |
| Resize | 801 / 1,017 / 1,079 | 817 / 1,092 / 1,365 | 4 | 184 |
| 256 nested hidden cycles | 270 / 292 / 345 | 86 / 100 / 133 | 2,049 | 173,576 |
| Unchanged editor | 48 / 53 / 57 | 49 / 54 / 63 | 2 | 672 |
| 100 cached tree reads | 0.333 / 0.334 / 0.334 | 0.333 / 0.334 / 0.375 | 0 | 0 |
| Edit and frame | 166 / 182 / 197 | 166 / 181 / 216 | 43 | 8,848 |
| Undo and redo | 307 / 324 / 351 | 310 / 339 / 354 | 84 | 17,244 |
| Edit, frame and tree | 17,006 / 18,406 / 20,887 | 8,961 / 11,446 / 15,083 | 150,100 → 60 | 48,214,512 → 1,566,284 |

The original three runs showed an undo/redo p95 of 324 → 826 µs. Two extra runs brought the five-run medians much closer. Numeric clicks, labels and resizing still have higher tails. Treat the small timing changes as observations. The deterministic allocation and work counts make better regression checks.

In the initial build with the renderer, both versions measured 256 bytes per `NodeSpec`, 104 per `EventSpec`, 176 per `AccessRun`, 96 per `Quad` and 192 per GPU instance. These sizes exclude heap buffers. A hidden stationary subtree now needs only one visibility walk when ancestors precede descendants and no other hidden range displaces it. A moving child still checks its own reach. Stationary transformed boxes and their shadows are clipped before rotation. A shadow may remain visible when its box is outside the window. A zero-size parent that can transform overflowing children conservatively keeps cycling.

The grid has 100 rows of 100 leaves. The label case replaces one leaf in ten with text. Resize alternates widths of 720 and 800. Pointer moves query the already built clickable grid. The numeric handler pays for the boxed event specification. An owned four-byte string adds one allocation per row item. Changing that representation involves the public event model and the trade-off between single and multiple handlers. The layout and replay guards still cover input delivery, shaping generation, viewport changes, selection painting and atlas resets.

The editor uses 10,000 lines in a scrolling parent. A changed tree still exposes every laid-out line. Refilling vectors avoids constructing a fresh set of character arrays for each run. Logical text order is independent of the visual bounds that enclose right-to-left and mixed glyphs. Unchanged access reads are batched in groups of 100 to exceed timer resolution. The undo case includes both undo and redo, each followed by a frame.

### Core recheck

Ten alternating pairs compared the reviewed code with the same baseline. The new workload builds 34 rows with 22 colored spans each before sampling. It measures warm frame construction and cache hits, including layout and emission. These are medians of per-process p50 / p95 / p99 in µs.

| Workload | Baseline | Reviewed | Allocation requests |
| --- | ---: | ---: | ---: |
| Highlighted rows | 51.9 / 58.2 / 68.6 | 20.5 / 22.9 / 24.3 | 0 |
| Nested hidden cycles | 270 / 285 / 297 | 84 / 92 / 96 | 2,049 |
| Edit and frame | 166 / 187 / 215 | 167 / 185 / 207 | 43 |
| Undo and redo | 315 / 378 / 482 | 310 / 342 / 365 | 84 |
| Edit, frame and tree | 16,214 / 18,946 / 23,238 | 9,262 / 11,693 / 13,629 | 150,100 → 60 |
| String click | 1,597 / 1,885 / 2,073 | 1,726 / 2,439 / 3,323 | 20,000 |
| Numeric click | 1,390 / 1,685 / 1,801 | 1,439 / 2,152 / 2,576 | 10,000 |

Click construction looked slower. Sixteen further alternating pairs ran the same binaries through the numeric grid, stopping before later workloads. String clicks measured 1,677 / 2,026 / 2,214 → 1,641 / 1,929 / 2,037 µs. Numeric clicks measured 1,400 / 1,718 / 1,838 → 1,383 / 1,688 / 1,794 µs. Neither slowdown repeated.

The standalone Core build measured 112 bytes per `EventSpec` on both revisions. Building Core alongside the renderer enables `smallvec/union` through Cargo feature unification. The standalone build lacks that feature, explaining the extra eight bytes per event specification compared with the initial results. String and numeric grids requested 1,160,000 and 1,120,000 bytes respectively on both revisions.

## C and Odin ownership

The C node query now retains only the returned strings. Run queries keep a separate, reusable copy of the requested strings and character arrays. Requesting a count avoids copying runs. The C ABI is unchanged. [The allocation test](../crates/kui-ffi/tests/messages.rs) uses 501 runs with a warm core tree.

| Query | Allocations before | Allocations after |
| --- | ---: | ---: |
| Repeat node snapshot | 2,504 | 0 |
| Count runs | 2,501 | 0 |
| Read one run into an empty buffer | 2,501 | 6 |
| Repeat a full read | 2,501 | 0 |

## Renderer

Run `KUI_MAPPED_FRAMES=1 cargo xtask render-cost f3fccf7b` and repeat with `KUI_MAPPED_FRAMES=0`. The [paired workload](../scripts/render-cost.rs) compares captured pixels, alternates the two renderers on one device, discards five warmups and measures 61 samples per renderer. Each table entry is the median of seven run medians in microseconds. Total time includes a blocking wait for GPU completion.

| Upload path and workload | Submit before | Submit after | Total before | Total after |
| --- | ---: | ---: | ---: | ---: |
| Mapped, 1,000 distinct images | 4,211 | 753 | 6,764 | 2,346 |
| Mapped, one image repeated | 63 | 42 | 407 | 350 |
| Mapped, two images alternating | 325 | 295 | 839 | 786 |
| Mapped, text rows | 34 | 34 | 366 | 360 |
| Mapped, solid and mask runs of 20 | 111 | 113 | 626 | 653 |
| Queue, 1,000 distinct images | 4,301 | 834 | 6,794 | 2,297 |
| Queue, one image repeated | 87 | 82 | 443 | 432 |
| Queue, two images alternating | 339 | 339 | 818 | 812 |
| Queue, text rows | 87 | 87 | 662 | 662 |
| Queue, solid and mask runs of 20 | 305 | 301 | 1,005 | 985 |

All paired captures matched, including fragments and opacity groups. Warm 1,000-image frames went from 1,000 uniform writes to zero. The debug preparation probe measured 5,206 → 362 µs. It excludes submission and is separate from the release numbers above.

After three runs, alternating queue images appeared slower at 579 → 736 µs for submission. Four extra pairs ranged from 325–339 before and 321–339 after. The seven-run medians match. The mapped solid/mask case still had a 27 µs difference in wait-inclusive medians. The median of the seven within-run differences was +3 µs. This workload has no textures and bypasses the image writes.

A texture bind already records its last prepared frame. The renderer now remembers the frame when the shared image uniforms last changed. Only older binds need another write. Dimensions are fixed for the lifetime of a bind. Ordinary image frames can ignore clock ticks. Frames containing custom fragments conservatively preserve the clock. This adds one 32-byte uniform record and one frame number per renderer, with no growth per texture. A resize, new bind or change to a shader-visible uniform still writes the new data.

## Regression checks

Use `cargo xtask test --node -j 4` for the workspace, Node and the C examples. Run `cargo xtask odin test` for Odin. The focused checks below exercise the changed paths without thresholds on wall time.

```sh
cargo test --locked -p kui-core --test access_text --test access_clip --test text_budget --test text_hit --test cycle_culled
cargo test --locked -p kui-access --lib rtl_character_offsets
cargo test --locked -p kui-ffi --lib --test messages access_
KUI_REQUIRE_GPU=1 KUI_CAPTURE_STRESS=1 cargo test --locked -p kui-wgpu --lib --tests
```

The [frame measurements](frame-performance.md) and [renderer measurements](render-performance.md) cover the earlier changes. Compare their figures only with runs using the same revision, fixture and build profile.
