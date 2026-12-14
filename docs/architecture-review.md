# kui architecture review

14 December 2026 · revision `a4a98dfd` · macOS, Apple M3 Pro

**Follow-up.** The findings below describe the baseline at `a4a98dfd`. The implementation and [measurement record](frame-performance.md) follow this review. Source line numbers below refer to that baseline.

**Keep the crate boundaries. Fix the frame contract first.** Core can already take supplied inputs and produce a borrowed display list, atlas, commands, events and accessibility data. That makes the core testable without a window. The largest correctness gap is that two paths through the same core disagree on what constitutes a new frame. Separately, the renderer can erase the host's work and channel publications can share identities despite different data.

This is a system-level review of the kui workspace. Findings marked **reproduced** use small public-API programs against this revision. **Inspection** identifies code paths and proposed checks. Performance numbers are local measurements. The review and the follow-up measurements use the same workloads.

## Findings to fix first

| Priority | Trigger | Observed consequence | Owner |
|---|---|---|---|
| P1 | Animation replay | A focus handler disappears and a mounted loop gets a stop command | Core frame lifecycle |
| P1 | Replay of a line declaring a transition | An entire segment disappears | Core builder and geometry |
| P1 | Replay after reading accessibility or starting a trace | Old bounds, duplicate frame IDs | Core output and trace |
| P1 | Two windows sharing an extension | A build in one window validates stale content in the other | Extensions and window driver |
| P1 | Host pass with `Load` and backdrop blur | Existing host pixels outside the UI become transparent | wgpu |
| P1 | Two publications derived from one channel revision | Different bytes compare equal, live revisions become unreachable | Channel |
| P2 | Virtual list size changes without a geometry change | Accessibility still reports the old count | Core accessibility |
| P2 | Only a transform changes | Diagnostics label the drawing unchanged | Core diagnostics |

### 1. A skipped view loses persistent declarations

**Reproduced** After an ordinary build, changing window focus queued one event. After a successful animation replay, the same change queued zero. In a second view with a stable looping sound, the command batches were `Play(1)`, empty, `Stop(1)` on replay, then `Play(2)` on the next build. This verifies the commands, without using an audio device.

[Replay](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/reframe.rs#L116) skips declarations and calls the ordinary finish path. [Window handlers](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/emit.rs#L950) are replaced from a staging slot already consumed by the last build. [Dispatch](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/dispatch.rs#L446) then has no recipient. [Audio reconciliation](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/emit.rs#L1762) interprets an [empty declaration set](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/audio.rs#L655) as removal.

Move declaration replacement into the build-only part of the frame. Retain subscriptions and mounted audio across replay. Keep time-dependent updates and command draining separate. Test two replays, then a real build omitting the declarations. Expect the handler to persist until omission, exactly one stop at omission, and no repeats of one-shot commands.

**Exposure.** [Native apps](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/app.rs#L58) default to `view_state() == None`. A stable revision allows [eligible animation frames](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/gui.rs#L2716) to skip the view. The [CLI Lua host](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-cli/src/host.rs#L563) can supply such a revision. Affected hosts can temporarily return `None`. The core can also decline replay for unsupported declarations until parity tests pass.

### 2. Replay restores a partially built shape

**Reproduced** A two-pixel line from (120, 70) to (160, 110) declares a transition. An independent pulse drives the animation. At the same clock value the full build emits a segment with bounds (117, 67, 46, 46). Replay emits only the pulse.

The [builder records the spec](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/builder.rs#L1008) before [line placement](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/builder.rs#L1942) derives its floating box. [Replay](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/reframe.rs#L169) overwrites the finalized spec and never reapplies placement. [Polygon](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/builder.rs#L2068) and [path](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/builder.rs#L2398) have the same ordering by inspection.

Keep primitive placement alongside the replay record and run the same finalization after rule resolution and easing in both paths. Until then, reject these cases. Compare bounds, emitted primitives and hit targets for all three with an unrelated pulse and with their own animated styles.

### 3. Build identity is also used as output identity

**Reproduced** After warming the accessibility cache at width 41.68, the visible control widened to 90 and 100. Its accessible width stayed 41.68 on both replays. Full builds kept the two widths aligned. The trace timeline contained `[1, 2, 2, 2]` on replay versus `[1, 2, 3, 4]` for full builds.

[The build counter](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime.rs#L2477) stays fixed on replay. [Accessibility](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/dispatch.rs#L1545) then bypasses even its input check. [Recording](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/perf.rs#L848) reuses the counter and [trace lookup](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-trace/src/query.rs#L561) indexes by frame ID, so the duplicates cannot be addressed independently through that index.

Give each emitted frame a monotonically increasing sequence for snapshots and tracing. Keep the build generation for retained declarations, eviction and [range bookkeeping](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/emit.rs#L2516). Simply advancing the existing counter risks aging untouched live state. Test multiple reads per output, multiple outputs per build and trace lookup for every recorded frame.

### 4. Root validity belongs to each retained window

**Reproduced** Window A built a width of 40 at extension revision 1. At revision 2, `roots_unchanged()` correctly returned false. Window B built width 80. The check now returned true and A replayed width 40. Rebuilding A at the identical time gave 80. The probe uses two cores, one session and the same shared extension check as the [desktop driver](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/gui.rs#L2725).

[Each extension](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/slot.rs#L340) stores a single revision and generation. [The last build](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/slot.rs#L721) supplies the baseline for [the next check](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/slot.rs#L629), regardless of window. Save the root dependencies with the retained tree, or key them by window and clear them on window removal. Test both build orders, different root sets and closing then reopening a window.

### 5. Backdrop blur can erase a host pass

**Reproduced on GPU** On an explicitly resized 80 × 60 RGBA8 target with a green host pass, a small red UI and `LoadOp::Load`, pixel (79, 59) stayed `[0, 255, 0, 255]` without blur. With blur radius 4 it became `[0, 0, 0, 0]`. The UI center stayed red. Both samples outside the UI lost the host color.

[The API promises preservation](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L2554). [Blur switches the first pass to an offscreen texture](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L2923), so `Load` reads that texture. [The final blit](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L2980) clears and replaces the host target. Changing only the final load operation would still leave the blur sampling the wrong background.

Support an explicit readable host color source with matching extent for true backdrop blur. The existing contract guarantees only a render attachment. For that case, preserve the host with a documented fallback or report the unsupported combination before encoding. Also validate [scratch sizing](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L2043) against the target extent. Extend the [host-pass test](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/tests/capture.rs#L211) with two changing host colors, a resize, both load modes, and checks inside and outside the blur.

### 6. A channel revision can name two different snapshots

**Reproduced** Publish bytes `[1]` and `[2]` separately from the same initial channel. Both snapshots have revision 2, compare equal and produce equal handles. After a live revision 3, another publication from revision 1 moved resolution back to 2. Dropping that last publication made resolution return `None` while revision 3 was still alive.

[Equality](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-channel/src/lib.rs#L347) depends on identity and revision. [Publication](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-channel/src/lib.rs#L485) derives the next revision from the caller's snapshot, and [registration](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-channel/src/lib.rs#L421) tracks a single weak latest value for [resolution](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-channel/src/lib.rs#L745). This breaks [ADR 0065](adr/0065-a-data-channel.md#L44) and can invalidate any consumer's revision-based caching.

Allocate revisions and update the registry in one serialized operation per identity for all publication paths, including append and bytes. Preserve access to the newest surviving snapshot, pruning dead weak entries. Specify separately how an append from a stale base treats intervening rows. Test branching, concurrent publication and dropping snapshots out of order through the Rust API and binding handles.

### 7. Virtual row metadata is absent from the accessibility cache key

**Reproduced on full builds** With the same visible indexed item and fixed geometry, changing the declared list length from 500 to 1,000 left both `row_count` and `set_size` at 500. This survives disabling replay.

[The input hash](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/access.rs#L1266) omits `row_counts` and `indexed`, which [table positioning](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/access.rs#L1714) reads through [composite metadata](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/composite.rs#L244). Include both in the cache dependencies. Test a count-only change and an index-only change for lists and tables. Compare the cached answer against a fresh core.

### 8. Drawing diagnostics miss transform-only updates

**Reproduced** Rotating a non-square rectangle through 0.1, 0.2 and 0.3 turns changed its clip transform. The unchanged flag read `None`, `Some(true)`, `Some(true)`. [The digest](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/cause.rs#L715) omits the transform, inner clip and inner radius. This makes attribution misleading. The probe did not establish a skipped GPU draw.

Include all rendering-relevant clip fields in the digest. Add a table-driven test varying one field at a time, plus a genuinely identical control frame.

## Render path and performance

### First target — remove repeated key searches from replay

**Measured** [Replay](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/runtime/reframe.rs#L169) calls [a linear position search](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/tree.rs#L356) for every recorded spec. With N nodes and K declarations to revisit, lookup alone can cost O(N × K). K includes declarations on nodes whose values are currently stable.

| Leaves declaring transitions | Full build, µs | Replay, µs |
|---:|---:|---:|
| 100 | 16 | 16 |
| 1,000 | 167 | 312 |
| 2,000 | 348 | 915 |
| 5,000 | 1,258 | 4,905 |
| 10,000 | 3,299 | 17,891 |

At 10,000 leaves replay took **5.4 times as long** and exceeded a 60 Hz frame interval before GPU submission. A 600 × 400 view contained one animated pulse and N indexed 1 × 1 leaves with declared transitions. Many leaves were offscreen. Both cores were warm and recording-enabled. For each size, 35 paired samples alternated execution order at identical clocks. Values are the median of three run medians. Release core with one codegen unit, Rust 1.99.1, probes at opt-level 3. This stresses dense declarations. It does not predict an ordinary app's frame time.

Record the final node index when each node is inserted and keep its key as a check. Validate indices against the retained tree before mutating replay state. Fall back on a mismatch. Keep this storage proportional to recorded declarations. Benchmark zero, sparse and dense declarations, including a rebuilt subtree with shifted indices. Check output parity before accepting any timing win.

### Second target — remove whole-document work on unchanged accessibility reads

**Measured** First `access_tree()` read after each unchanged full build of a focused multiline editor. Median of three run medians, 27 timed reads per run after warmup, 1,200 × 800 at scale 2. Frame construction is outside the timer.

| Lines | Document bytes | Median read, µs |
|---:|---:|---:|
| 500 | 28,780 | 5 |
| 10,000 | 597,780 | 89 |
| 50,000 | 3,077,780 | 614 |

[Cache validation](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/access.rs#L1346) obtains [displayed text](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/edit.rs#L1488) and hashes it, even for an unchanged document. [Tree construction](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-core/src/access.rs#L1499) asks again on a miss. Use editor identity plus a revision covering every change to the accessible value, including replacement, preedit and masking. Keep selection and focus dependencies. Materialize the string only on a miss. Verify a new editor reusing a key, IME commit/cancel and secure text. This cost is conditional on a consumer requesting accessibility.

[The C count query](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-ffi/src/access.rs#L16) also clones the entire tree before testing for a null or zero-capacity output. Return the borrowed count directly in that branch. Keep the owned snapshot for calls that expose string pointers.

### GPU preparation and retained resources

**Inspection only.** These changes need counters and workload measurements before estimating a benefit.

| Area | Evidence and proposed change | Verification |
|---|---|---|
| Texture preparation | [Bind retention](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L2791) calls [a locking helper](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L708) per existing bind. Each draw also takes the [texture cache lock](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L628) and writes globals, including repeated images. Resolve resources once per unique ID and revision per frame, keep per-draw UVs and order, and invalidate binds on removal or replacement. Keep GPU work outside long shared critical sections. | Compare 1,000 draws of one image with 1,000 unique images. Count locks, uniform writes, uploads and CPU prepare time. Cover two windows sharing a device and an image changing size. |
| Capture playback | [Packet decoding](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-cli/src/testing/drawing.rs#L246) creates fresh texture and fragment IDs. [The capture renderer](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/capture.rs#L36) persists across calls. [Normal eviction](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-wgpu/src/lib.rs#L2778) consumes drop records that a standalone packet never sends. Repeated playback can retain resources for the process lifetime. | Release transient packet resources after submission, or bound a capture-specific cache. Replay a textured, fragment-backed packet 1,000 times in one process. Assert cache counts plateau and pixels match. No memory growth figure was measured. |
| Kit instance state | [Kit's state table](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/addons/kit/src/ctx.tl#L151) holds strong entries by [window and instance](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/addons/kit/src/kit.tl#L117). [Data controls](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/addons/kit/src/data.tl#L86) store channel and field references there. Closing a window clears native routing but has no matching cleanup here. | Remove unused retained references. Release window-owned state on close and reconcile unmounted controls after actual declarations, preserving retained instances and historical snapshots. Exercise repeated open, scroll, close and collect cycles. |

## Responsibility review

The useful boundary to strengthen is the one between **building a view**, **emitting an output** and **presenting it**. The owner of each dependency should also own its invalidation. The table covers the first-party systems, with deeper verification on the frame and render paths. Recommendations without a reproduction are design judgments.

| System | Responsibility and assessment |
|---|---|
| Core, session, windows and extensions | Keep shared resources in `Session` and view-dependent state with each `Core`. Window-local validity must follow its retained tree. Share ordinary and replay frame setup and completion. Make declaration commit explicit. |
| Tree, keys, layout, rules, theme, tokens, retention and lazy branches | Core should continue to resolve styles and layout. Let the builder own final primitive placement and the node index. Tie replay records to that tree. Keep layout reuse separate from output freshness. |
| Animation, departures and rendering | Recompute clock-dependent values for each output. Preserve retained declarations while animations run. Keep the borrowed display list and atlas as the renderer boundary. Check quads, clip transforms and hits together. |
| Input, focus, selection, scroll, editor and widgets | Dispatch queued input against the prior tree once, before building. Keep editing semantics and focus in core. Drivers translate platform events and implement IME, clipboard and cursor effects. Make the test driver exercise the same preparation hook. |
| Text, font discovery, shaping, glyph atlas, images, SVG and paths | Keep asset discovery and file updates at the host boundary, with prepared data and revisions in core. Preserve separate shaping, raster and upload caches. Verify font replacement, scale changes and atlas resets across two renderers. Keep the cosmic-text fixture suite as a shaping compatibility check. |
| Accessibility and `kui-access` | Core derives semantic snapshots, the bridge translates and publishes them. Fix invalidation before adding incremental bridge updates. Compare the cached tree with a fresh tree after geometry, list metadata and editing changes. |
| Audio, menus, dialogs, capture and other effects | Core describes desired state and emits requests. Hosts own devices and completions. Separate persistent mounts from one-shot effects so a replay neither cancels a mount nor repeats a command. |
| `kui-wgpu` and packed GPU data | GPU owns device resources and renderer owns target-specific state. Make source pixels and extent explicit for host compositing. Keep capture resource lifetime independent from the live display stream. |
| Native desktop, headless, mobile and test drivers | Keep pacing, surface acquisition and OS integration local. Share the bounded build and settle decision below. Verify event delivery and final output parity with a fixed clock. |
| `kui-web` and `kui-web-lua` | The portable runner should use the same settle rule. [The packaged Lua runner](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-web-lua/src/lib.rs#L15) imports [its ABI implementation from examples](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/examples/web/host.rs#L1). Move shared host code and asset selection into a production-owned module consumed by examples. |
| `kui-value`, `kui-derive`, schema, `kui-channel` | Keep wire values and generated conversions independent of runtime state. Enforce channel publication identity in one crate. Add branching and stale-handle cases to binding conformance. |
| `kui-ffi`, C, Odin, `kui-node` and JS packages | Keep adapters responsible for ownership, encoding and call lifetimes. Avoid a second deep copy on count queries. Test partial output buffers and stable strings alongside existing scene conformance. |
| `kui-lua`, `kui-addon-schema`, Kit and `kui-runner` | Preserve the split between language conversion, component contracts and packaged app loading. Give Kit a lifecycle for state held in a shared interpreter. Verify retained components survive replay and release on teardown. |
| CLI, devtools, `kui-trace`, `kui-perf` and `kui-test` | Keep recording, query and presentation separate. Use unique output identities and complete drawing digests. Bound packet replay resources. Make keyboard tests wait for a specific focus condition. |
| Examples, scripts, CI and fuzz targets | Use examples as integration consumers. Add paired full-build and replay cases to conformance. Generate sequences of state changes with fixed time and persist minimal mismatches. Keep hardware timing comparisons separate from deterministic correctness assertions. |

### Where the frame drivers diverge

**Inspection.** [Desktop](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/gui.rs#L2739), [headless](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/headless.rs#L699) and [Drive](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/testing.rs#L146) rebuild once if layout changes a lazy branch decision. [Mobile](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/mobile.rs#L353) and [web](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-web/src/lib.rs#L299) build once before consuming output. They can expose an intermediate branch until a later tick. Drive also skips the [preparation hook](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-native/src/app.rs#L53), so a test may miss input that real hosts drain there.

Extract a small shared function that builds once and rebuilds at most once when `rerun_owed()` is true. Keep preparation, event delivery and presentation outside the retry. Test a viewport crossing a lazy breakpoint with queued input. Assert one preparation, the expected view count, one settled output and one delivery. Preserve each driver's scheduling policy.

## Implementation order and verification

1. Add a paired-frame harness. Warm two identical cores, advance identical clocks and inputs, then force a full build on one and request replay on the other. Assert replay actually ran. Compare quads, clips, hit results, events, audio commands, accessible nodes and individually queryable trace records. Include two windows and a real unmount.
2. Repair declaration lifetime, geometry, window dependencies and output identity. Fix row metadata and drawing digests with focused tests. Treat the host-pass and channel defects as independent fixes with their own regression cases.
3. Replace replay key scans and repeat sparse and dense measurements. Then address editor reads, measure GPU preparation, and bound resource lifetimes. Use counts and pixel equality alongside timings.
4. Consolidate driver settling after recording existing behavior in tests. Keep platform integration outside the shared function.

### Checks performed

| Check | Result |
|---|---|
| `nu scripts/test.nu` | 3,382 passed, 2 failed, 24 ignored across 288 Rust suites. Both failures were Kit keyboard walks. |
| Isolated serial rerun of the two failures | Both passed. |
| `nu scripts/test.nu --no-artifacts -j 3` | 3,384 passed, 0 failed, 24 ignored across 288 suites. Used the first run's rebuilt artifacts. |
| Node binding and package tests | 312 passed across three test files. |
| `nu scripts/odin.nu test` | Seven headless examples passed, including the wgpu host and 67 matching conformance scenes. |
| `nu scripts/portable-core-smoke.nu` | Native and Wasm outputs matched at `131313`. |
| `cargo check --locked -p kui-web` | Passed for `wasm32-unknown-unknown --all-features` and `wasm32-wasip1 --features packed-gpu`. |
| Standalone probes | Six local CPU programs and a GPU readback reproduced the findings. The [regression checks](frame-performance.md#correctness-checks) cover these cases in the workspace. |

The initial failures involved [Alt navigation while editing](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-cli/tests/run.rs#L1845) and [tab order past charts](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-cli/tests/run.rs#L1904). The [120 ms timer](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-cli/tests/run.rs#L1645) and [fixed wait for editor focus](https://github.com/qxuken/kui/blob/a4a98dfdb10e2f3931fdaaf8ba0b44eb34c43b3a/crates/kui-cli/tests/run.rs#L1819) make timing a plausible cause. The reruns do not prove it. Wait for explicit focus or a settled frame with a bounded timeout, then repeat under load.

The pass covered first-party subsystem boundaries and selected implementations at the stated revision. It did not audit vendored dependencies line by line, run a fuzz campaign, or validate a live browser, physical mobile device, screen reader, Windows or Linux. The GPU result is from one local backend.
