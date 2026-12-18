# Changing text with Core Text enabled

18 December 2026 · Apple M3 Pro, 36 GB · macOS 27.2.1 arm64 · Rust 1.100.1 · release · GPUI 0.3.0 · Kui alpha.91

[Post-cleanup measurements](ui-comparison-cleanup.md) · [Window captures](../tools/ui-comparison/cleanup-run/screenshots/README.md)

[First Metal results and three sample apps](ui-comparison-metal.md)

[Reproduce](../tools/ui-comparison/README.md#kui-optimization-comparison) · [Medians](../tools/ui-comparison/profile.csv) · [Individual launches](../tools/ui-comparison/profile.jsonl) · [Memory trace](../tools/ui-comparison/profile-memory.csv) · [Frame timings](../tools/ui-comparison/profile-phases.csv)

**Kui spent 11% less CPU per changing-text update than GPUI, and 10% less than the previous Kui build.** It won all six matched trials against each. GPUI won all six when redrawing unchanged labels, and it used less memory in every changing-text trial.

## Whole-process results

Medians across six launches per scene and build. The counters change in all 25 rows on each update. The repeat control rebuilds and submits the same labels at the same requested cadence. Idle stops requesting frames.

| Measurement | Previous Kui | Current Kui | GPUI with Core Text |
| --- | ---: | ---: | ---: |
| Changing labels, CPU ms/update | 0.936 | **0.845** | 0.947 |
| Changing labels, kernel ms/update | 0.349 | 0.354 | **0.236** |
| Changing labels, million instructions/update | 2.814 | **2.373** | 7.160 |
| Changing labels, updates/s | 119.9 | 119.3 | 120.0 |
| Changing labels, p95 callback interval ms | 8.56 | 8.61 | 8.49 |
| Changing labels, physical footprint MiB | 161.6 | 159.8 | **153.4** |
| Changing labels, RSS MiB | 99.6 | 97.6 | **92.2** |
| Changing labels, peak footprint MiB | 237.8 | 236.0 | **153.4** |
| Repeated labels, CPU ms/update | 0.598 | 0.628 | **0.486** |
| Idle footprint MiB | 46.8 | 46.7 | **38.3** |
| 10,000 grid elements, CPU ms/update | 1.621 | 1.719 | 7.674 |
| First view, changing labels ms | 171 | 183 | 165 |
| First view, all 24 launches per build ms | 180 | 173 | 168 |

**How much came from fixing the benchmark?** The previous Kui build already came close to corrected GPUI on changing text. Only the difference from previous to current Kui measures this optimization round. Current Kui used 16% fewer instructions and saved a median 0.105 ms of CPU within each matched pair against previous Kui, and 0.162 ms against GPUI. Those paired savings differ from subtracting separate medians. Individual CPU times ranged from 0.52 to 1.01 ms for current Kui and 0.79 to 1.14 ms for GPUI.

**What remains expensive?** GPUI uses less kernel time and has a lower cost per repeated frame. Moving from repeated labels to fresh counters added about 0.22 ms for current Kui and 0.46 ms for GPUI by separate medians. The control includes scheduling, drawing and cache behavior. This difference cannot be attributed entirely to shaping. Both frameworks were near the display limit. The CPU advantage did not translate into higher callback throughput.

Repeated-label and grid CPU medians rose 5% and 6% against previous Kui. Each case used slightly less CPU in four of six matched pairs, with median paired savings under 0.005 ms. The grid did retire about 1% more instructions consistently, despite the isolated instance-packing gain. These controls do not establish an overall improvement. Startup was also mixed. The first changing-text marker arrived later than previous Kui in five pairs, while the pooled first marker was slightly earlier. There is no convincing launch win in this round.

## Correcting the comparison

I previously enabled the default features of both GPUI crates. In 0.3.0 the `gpui` crate enables `font-kit`, but `gpui_platform` defaults to `multithreaded` alone. Its macOS backend selects `NoopTextSystem` without the platform feature. That stub returns glyph IDs and layout widths but empty rasters. The old profile showed `NoopTextSystem::layout_line`. Its CPU, memory and startup results for text and idle are invalid. I withdrew them from the [first study](ui-comparison.md) and [first optimization study](ui-comparison-followup.md).

[The manifest](../tools/ui-comparison/gpui/Cargo.toml) now enables the backend explicitly. Before measurement [the GPUI probe](../tools/ui-comparison/gpui/src/main.rs) rasterizes W, 0 and 9 with the system font at 14 px and 2× scale in a separate process. It fails on any empty glyph. A fresh eight-second process sample showed `AppleTextSystem` and `CTLineCreateWithAttributedString`. This checks the backend and exercised code path. It does not compare the final screen pixels across frameworks.

In [ten alternating pairs of direct calls](../tools/ui-comparison/profile-coretext.csv), the median time to lay out 25 labels was 286 µs with the Apple backend and 8 µs with the placeholder. The median of the process CPU averages was 425 vs 10 µs per batch. Other builds were running, and individual platform medians ranged from 276 to 641 µs. The [microbenchmark](../tools/ui-comparison/gpui/examples/coretext.rs) bypasses the window's line cache. It diagnoses the previous error. It cannot be added to the old timings to estimate a corrected result.

## Where Kui spent time

### Text shaping and layout

The [plain label path](../crates/kui-core/src/text.rs) previously retained eight versions of each changing label. A 20-row test counted 160 layouts. Now similar labels with consecutive misses can reuse storage from two frames back, keeping the last frame available for queries. The same test limits the stream to 40 layouts. A recently evicted value seen again can enter the normal cache. Caret rows retain their separate four-entry undo history. The general cache budget is unchanged. A first return to older labels can require additional shaping.

For an eligible [single-word edit](../crates/kui-core/vendor/cosmic-text/src/buffer_line.rs), the shaper now reuses unchanged words. It checks printable ASCII, unchanged attributes, equal byte length and substitutions of digits for digits or letters for letters inside one word. The entire affected word is shaped again, so ligatures and kerning can change. Layout is recomputed. Changes to punctuation or spacing, different word lengths, non-ASCII text and unsupported styles take the full path. Tests compare fast and full layouts at multiple widths, including ligature changes and rejected edits.

[Ten headless pairs](../tools/ui-comparison/profile-labels.csv) at 2× scale timed 340 of 400 frames per process. Values below are medians of per-process measurements. Fourteen sampled frames per case had identical glyph fingerprints in both versions, including positions and referenced atlas bytes.

| 25 rows | p50 µs before → after | p95 µs before → after | Closing cache estimate KiB before → after |
| --- | ---: | ---: | ---: |
| Changing counters | 92.5 → 53.1 | 234.5 → 112.7 | 3,900 → 975 |
| Same labels | 11.7 → 11.8 | 27.8 → 29.0 | 487 → 487 |
| 200 forward, then reverse | 113.8 → 107.9 | 276.5 → 266.1 | 63,573 → 52,282 |
| Mixed scripts and emoji | 82.4 → 80.5 | 216.0 → 211.0 | 2,041 → 510 |

The changing counters improved 43% at p50. An isolated experiment keeping history length at two in both builds measured 85.2 → 53.9 µs when enabling word reuse alone. The reverse pass still refills the ordinary cache, and its combined timing hides individual return misses. Mixed-script and static timing differences are small relative to the system noise.

### Event loop

Instrumented warmed frames showed roughly 40 µs per frame for the current monitor, refresh rate and available display names. The [macOS pane](../crates/kui-native/src/pane.rs) now invalidates those readings on screen configuration, window screen or backing changes. Incomplete readings retry. Reusing a complete reading took about 0.5 µs. Zoom and fullscreen state are still read live. On a continuing animation, [the pacer](../crates/kui-native/src/pacer.rs) can arm the display link directly, avoiding an extra redraw request. The existing redraw path handles an available tick, resize, missing acquisition worker or disabled link.

Four additional alternating pairs with native frame statistics measured the last 120 frames after 120 warmups. The view p50 fell from 130.9 to 87.3 µs. Layout stayed near 50 µs and render/submit near 171 µs. Total measured frame work fell **353 → 310 µs** at p50 and **383 → 336 µs** at p95. This internal timer excludes drawable wait and parts of the run loop and other threads. The process CPU measurements include those threads.

### Metal and memory

In a separate [12-second diagnostic](../tools/ui-comparison/profile-memory.csv), macOS reported the following dirty categories around 2.1 seconds after the first view. These account for most of the memory difference. The totals include smaller categories too.

| MiB | Previous Kui | Current Kui | GPUI |
| --- | ---: | ---: | ---: |
| Unmapped graphics | 111.0 | 111.0 | 105.5 |
| IOAccelerator graphics | 3.7 | 3.7 | 6.4 |
| IOSurface | 16.8 | 16.8 | 16.8 |
| Malloc Small | 18.1 | 16.1 | 12.0 |
| Total physical footprint | 161.6 | 159.4 | 152.5 |

In this run, small allocations explain about 4 MiB of the remaining gap. Net graphics charges explain about 3 MiB. The two-frame history saved about 2 MiB of actual heap charge. At 12 seconds the totals were 161.7, 159.7 and 154.7 MiB respectively. These are individual process traces, insufficient for conclusions about long-session growth.

Both Kui versions held 187 MiB of unmapped graphics at 0.2 seconds and 111 MiB by 2.1 seconds. In an isolated renderer test, skipping all atlas writes still reached about 214 MiB versus 215 MiB normally. The pinned wgpu-core 30.0.2 queue schedules a zero-buffer clear at initialization, which activates Metal's blit path. The transient is consistent with the [earlier controlled Metal experiments](backlog/closed-2026-09.md). The measured 76 MiB drop is graphics memory. The glyph cache cannot recover it.

GPUI usually commits render and present together. Kui submits through wgpu and then schedules the drawable on the same queue with a separate command buffer. The pinned encoder disallows mixing raw Metal and wgpu recording on one encoder. Deferring polling shifted work to submission and retained an extra slot, so that change was discarded. Inlining [instance packing](../crates/kui-core/src/gpu.rs) across crates and borrowing the clip saved roughly 6% of packing instructions, about 0.15% of whole-process text instructions. The pixel comparisons matched across 12 workloads on each of the mapped and queue upload paths. There is no evidence here of a large GPU execution improvement.

## What the measurements cover

The previous Kui build came from 92150511 plus the [first-round source patch](../tools/ui-comparison/round1.patch). The current build adds the changes above. The same harness and lockfiles were used for both. All three apps ran in fresh processes at a requested 640 × 560 window size with their default fonts. After one warmup per binary, each scene used all six launch orders. Each process ran alone among the probes. A parent timer recorded the first application view, drained 600 ms of updates and sampled another 1.5 s. CPU includes user and kernel time across threads divided by the number of view callbacks. Peak is the process lifetime maximum through the end of sampling. Ending physical footprint includes graphics resources. Callback intervals and startup markers do not measure visible presentation or input latency.

This is one Mac with variable background compilation and indexing. The runs represent one short animated workload, with no caret movement, IME, scrolling or selection. Small timing changes are uncertain. The corrected study reran Kui and GPUI only. Direct painting can make the GPUI grid much cheaper than its 10,000-element layout.

Checks included the core library, text direction, cache budget, caret and allocation tests, private shaper tests, GPU packing and rendering checks and 188 native release tests. One personal dictionary test and three upstream doctests were ignored. The full workspace, other platforms, physical monitor swaps and live resize were not exercised.
