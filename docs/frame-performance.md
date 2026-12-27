# Frame performance and regression checks

14 December 2026 · Apple M3 Pro · macOS · Rust 1.99.1 · baseline `a4a98dfd`

The [architecture review](architecture-review.md) documents the failures before these changes. Reproduce the timings from the checkout root with `cargo xtask frame-cost`. Run on an idle machine, with the same power settings and toolchain on both revisions. Save each run's output alongside the revision and date. The script builds `kui-core` in release mode with one codegen unit and compiles [the workload](../scripts/frame-cost.rs) at optimization level 3. To run against an earlier checkout, bring over the probe and [xtask crate](../xtask) with its workspace entry and Cargo alias. Run `cargo check -p xtask` once to update the older lockfile.

The [render pipeline follow-up](render-performance.md) measures hit testing, clipped cycles, GPU submission, image batching and instance storage against the merged version of these changes.

## Animation-only frames

One animated pulse drives a 600 × 400 view of indexed, one-pixel leaves. Stride 0 means no additional transitions, 100 means every hundredth leaf declares one, and 1 means every leaf does. Some leaves are outside the viewport. Both cores are warm and record declarations. Each sample pair uses the same clock. The order alternates over 35 pairs, and the table reports the median of three run medians in microseconds. The CPU work ends before GPU submission.

| Leaves | Stride | Original build | Original replay | After indexing, replay | Quiet build | Quiet replay |
|---:|---:|---:|---:|---:|---:|---:|
| 100 | 0 | 7 | 6 | 6 | 7 | 6 |
| 1,000 | 0 | 73 | 64 | 63 | 73 | 62 |
| 2,000 | 0 | 145 | 126 | 129 | 144 | 124 |
| 5,000 | 0 | 363 | 320 | 321 | 361 | 313 |
| 10,000 | 0 | 727 | 638 | 643 | 726 | 631 |
| 100 | 100 | 7 | 6 | 6 | 7 | 6 |
| 1,000 | 100 | 74 | 65 | 64 | 73 | 63 |
| 2,000 | 100 | 147 | 133 | 133 | 146 | 126 |
| 5,000 | 100 | 370 | 354 | 324 | 366 | 319 |
| 10,000 | 100 | 743 | 783 | 657 | 739 | 648 |
| 100 | 1 | 16 | 16 | 14 | 16 | 14 |
| 1,000 | 1 | 159 | 291 | 153 | 160 | 150 |
| 2,000 | 1 | 323 | 853 | 312 | 319 | 302 |
| 5,000 | 1 | 987 | 4,366 | 957 | 910 | 886 |
| 10,000 | 1 | 2,898 | 16,801 | 2,691 | 2,800 | 2,610 |

The original columns use the run immediately before implementation. For a second comparison after all builds finished, I alternated the original review binary and the optimized workload three times. At 10,000 dense leaves, full builds measured 2,874 → 2,800 µs and replay measured **17,016 → 2,610 µs** (6.5× faster). The 1,000-leaf full build moved from 155 to 160 µs in this second comparison. That small difference warrants tracking alongside the faster replay.

[The retained declarations](../crates/kui-core/src/runtime/reframe.rs) now record final node indices. Replay validates their keys once before modifying state. This removes a linear key search per declaration. A timing run during compilation is a poor baseline. For example, while building and linting, the no-transition 10,000-leaf replay took 1,276 µs versus 638 µs in the original baseline. Repeat measurements under comparable load before attributing a change to code.

## Editor accessibility

First `access_tree()` read after each unchanged frame of a focused multiline editor at 1,200 × 800, scale 2. After warmup, each run measures 27 reads outside the frame build. The new counter reports nanoseconds to retain sub-microsecond measurements.

| Lines | Original, µs | After indexing, µs | Original recheck, µs | Final, µs |
|---:|---:|---:|---:|---:|
| 500 | 5 | 5 | 5 | 0.125 |
| 10,000 | 86 | 86 | 88 | 0.125 |
| 50,000 | 490 | 534 | 513 | 0.125 |

The final samples are close to timer resolution. The significant result is that the unchanged read no longer grows with the text length on this workload. Rebuilding a changed document still materializes its accessible text.

The [cache key](../crates/kui-core/src/edit.rs#L1491) now uses editor creation, content and metrics revisions, masking, layout and cursor state. It avoids constructing a document or converting cursors to absolute offsets until rebuilding the tree. A [C count query](../crates/kui-ffi/src/access.rs) also avoids cloning the snapshot. Test value replacement, composition and password masking with `cargo test -p kui-core --test access --test edit_value`.

## GPU and capture

Run the checks on a machine with a real adapter.

```sh
KUI_REQUIRE_GPU=1 cargo test -p kui-wgpu --lib texture_preparation -- --nocapture
KUI_REQUIRE_GPU=1 KUI_CAPTURE_STRESS=1 cargo test -p kui-wgpu --lib standalone_drawings
KUI_REQUIRE_GPU=1 cargo test -p kui-wgpu --test capture
```

The GPU test measures CPU preparation in the debug test profile, with three warmups and 15 samples per run. The numbers are medians of three run medians. The early runs overlapped compilation. Use the deterministic work counts for regression checks and the quiet timings as a reference. These are not GPU execution times.

| 1,000 draws | Original writes | Final writes | Original prepare, busy, µs | After deduplication, busy, µs | Optimized prepare, quiet, µs |
|---|---:|---:|---:|---:|---:|
| One repeated image | 1,000 | 1 | 17,533 | 563 | 199 |
| 1,000 distinct images | 1,000 | 1,000 | 19,004 | 17,368 | 5,117 |

Cold frames upload each distinct texture once and take two shared texture-map locks per new image, one for lookup and one for installation. Warm frames in both cases perform zero uploads and take zero shared map locks. Each distinct image still takes its own revision lock. A device-wide epoch invalidates renderer bindings when another window removes or replaces an image. Stable binds skip shared texture-map lookups, and repeated draws reuse globals while keeping their own UVs.

The capture stress check submits 1,000 changing drawings on a dedicated renderer. It verifies readback and checks that one texture, one bind and one fragment pipeline remain after each submission. The shared-device test checks that a second renderer sees replacement, revision changes and removal even when only the first receives the drop record.

[Host rendering](../crates/kui-wgpu/src/lib.rs#L2660) copies host pixels into the backdrop texture before a loaded blur. This requires a single-mip, single-layer target matching the renderer format with `COPY_SRC`. A loaded attachment without a usable copy source retains the host picture and skips backdrop blur. Clear passes can use blur without reading the host. Multi-mip or multi-layer views skip blur because the view does not expose its selected subresource.

## Correctness checks

| Contract | Regression coverage |
|---|---|
| A replay keeps window subscriptions, mounted audio, shape placement and hit targets. A real unmount stops the loop. | [Paired frames](../crates/kui-core/tests/reframe.rs) |
| Each output has fresh accessible bounds and an independently queryable trace ID. Shared roots are compared against the right window. | [Replay and multi-window tests](../crates/kui-core/tests/reframe.rs) |
| Row counts and indices invalidate accessibility, and transform changes invalidate the drawing digest. | [Accessibility](../crates/kui-core/tests/access.rs) and [frame causes](../crates/kui-core/tests/frame_cause.rs) |
| Every publication gets a new revision. An append takes rows from its base snapshot. Handles resolve the newest surviving revision. | [Channel branches and concurrent writers](../crates/kui-channel/tests/publication.rs), [saved fuzz inputs](../fuzz/src/channel.rs), C, Lua and Node tests |
| A settled frame prepares input once and delivers one lazy query decision. | [Native driver tests](../crates/kui-native/tests/before_frame.rs) and [shared builder](../crates/kui-core/src/runtime.rs#L2322) |
| Replayed instances retain Kit state. Replacement, unmount and window closure release it. | [Component replacement](../crates/kui-core/tests/instance_replay.rs) and [Kit integration tests](../crates/kui-lua/tests/kit.rs) |
| A resize with queued input and an animation crossing a lazy breakpoint each settle before presentation. | [Drive](../crates/kui-native/tests/before_frame.rs) and [shared native driver](../crates/kui-native/src/gui.rs) |

The shared browser ABI and font subset live under [kui-web](../crates/kui-web/host.rs). The packaged Lua runner and examples consume the same code. Kit's Teal sources generate both copies of the Lua modules. Check them with `lua addons/kit/build.lua --check`.

### Follow-up review

The final review found additional cases at the boundaries of the new code.

- Replacing the component at a stable key with identical props left the replacement's view count at zero. The test now observes one fill on replacement, another on a same-provider name change, and no extra fill on an unchanged placement.
- Borrowed and boxed fillers now forward window setup. The root test exercises both wrappers and a window reopening after teardown.
- An exiting sibling could take a virtual row's index. The row now reports 42 through the exit, where it previously reported 0. Cached list and table snapshots match fresh builds as the count and visible index change.
- Changing the available room during replay now triggers one settling build before presentation. A resize with queued input prepares once, builds twice and delivers one query decision.

## Review measurements

At `1bfeb026` I alternated the original binaries and the reviewed binaries three times per batch. Each cell below is the median of three run medians. Each replay measurement uses 10,000 dense declarations. Values are in microseconds. The first two batches ran alongside heavy compilation. The original full build alone varied from 3,742 to 8,742 µs between batches. This variation makes the timings unsuitable for a fixed pass threshold.

| Batch | Original build | Reviewed build | Original replay | Reviewed replay | Prepare, one image | Prepare, 1,000 images |
|---|---:|---:|---:|---:|---:|---:|
| Loaded 1 | 4,586 | 7,460 | 23,096 | 8,495 | 258 | 9,012 |
| Loaded 2 | 8,742 | 6,970 | 39,470 | 6,619 | 225 | 8,464 |
| Lighter load | 3,742 | 3,617 | 18,650 | 3,715 | 197 | 5,638 |

In the lighter batch, replay at 10,000 leaves with no extra transitions took 690 µs, and sparse replay took 706 µs. The unchanged 50,000-line editor read measured 1,332 µs before and 125 ns after. At 1,000 dense leaves, full builds measured 180 → 170 µs and replay measured 319 → 159 µs. Background work continued during this batch.

The reviewed workload compares the final paired clips, quad count, geometry, colors and clip indices outside the timer. Both texture workloads asserted zero warm uploads and shared texture-map locks, with one uniform write per distinct image.

## Verification on this checkout

- The workspace run passed 3,409 tests over 289 Rust suites with 24 ignored. The saved channel fuzz case now checks the revision consumed by an intervening append as well as lookup after it drops. The two timing-sensitive Kit CLI walks passed in both follow-up runs.
- The final focused checks passed 22 accessibility, 7 frame cause, 11 replay, 15 instance replay, 26 renderer unit and 12 GPU capture tests. GPU coverage includes clear, load, attachment-only fallback, changing host colors and target resize.
- All 312 Node tests and seven headless Odin examples passed. The Odin conformance run matched 67 scenes.
- Formatting and workspace Clippy with warnings denied passed. The native and Wasm portable core each returned 131313.
- Compilation checks covered the iOS simulator, Android arm64, WebAssembly browser examples, WASI packed GPU, the Lua runner and book examples. No live browser, mobile device or screen reader was exercised.
