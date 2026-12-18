# Kui, GPUI and the cost of an unchanged frame

[Newer results with background load checks](ui-comparison-quiet.md)

18 December 2026 · MacBook Pro M3 Pro, 36 GB, AC · macOS 27.2.1 · 120 Hz · arm64 Rust 1.100.1

[Reproduce](../tools/ui-comparison/README.md#allocation-and-presentation-rerun) · [Full suite](../tools/ui-comparison/latency.csv) · [Raw launches](../tools/ui-comparison/latency.jsonl) · [Previous study](ui-comparison-pacing.md)

**Kui had lower physical memory and lower median CPU per update than GPUI in every applicable scene.** Across matched launches, Kui used less physical memory at peak and at the end in 30 of 30 pairs, and less CPU per update in 21 of 24 active pairs. All three CPU losses were on unchanged text. GPUI had tighter view callbacks in every active scene and lower idle RSS.

**Unchanged text improved at the median.** The headless work improved by 8.7%. Whole-process CPU improved 2.9% in the full suite and 1.8% in the longer text run. Each Kui build led in three of six matched launches in each run. The measured improvement in the text path is clearer than the end-to-end effect.

| Unchanged text | Previous Kui | Kui | GPUI |
| --- | ---: | ---: | ---: |
| Full suite CPU ms/update | 0.697 | 0.677 | 0.701 |
| Longer run CPU ms/update | 0.609 | 0.598 | 0.647 |
| Longer run updates/s | 119.93 | 119.96 | 119.98 |
| Longer run callback p95 ms, pooled | 8.816 | 8.793 | 8.500 |
| Longer run callback intervals over 12.5 ms | 3/2,153 | 1/2,154 | 7/2,143 |
| Full suite peak MiB | 151.22 | 151.49 | 152.76 |

In the [longer run](../tools/ui-comparison/latency-text-recheck.csv) with [six paired launches](../tools/ui-comparison/latency-text-recheck.jsonl), Kui also reduced changing-text CPU from 0.706 to 0.672 ms, against 1.008 ms for GPUI. Across the six longer changing-text trials, Kui had [zero long intervals out of 2,155](../tools/ui-comparison/latency-text-cadence.csv), compared with 4 of 2,151 on prior Kui and 11 of 2,138 on GPUI. Changing-text CPU beat GPUI in all six orders.

## Reading the full suite

The [runner](../tools/ui-comparison/suite.py) discarded six warmups, then measured 153 launches of six builds. All used a 640 × 560 point content area at 2×. There were three rotations across seven scenes followed by three reverse rotations for the two Kui builds and GPUI on idle and the two text workloads. Each launch warmed up for 600 ms after first view and measured for 1.5 seconds. The longer checks used three seconds in each of the six possible launch orders. In the diagnostic files, `after` is the new Kui build.

The previous Kui executable comes from the preceding pacing study. All comparisons here use fresh runs of that binary. GPUI 0.3.0 passed the macOS glyph preflight. Other builds used iced 0.14, eframe 0.38.1 and Electron 45.8.2. All 42 window captures showed rendered content. Idle and unchanged-text content areas matched exactly between Kui versions, with zero different pixels in 1280 × 1120. The changing scenes advance independently.

This Mac also ran unrelated builds. A five-second check found a Rust compiler process in 46 of 77 samples during the desktop suite, including warmup. The [process counts](../tools/ui-comparison/latency-compiler-samples.csv) identify overlap without measuring compiler CPU usage. All launches are included. Compare builds within the same run. CPU time includes all threads, OS work and active helpers, and varies substantially between launches. Retired instruction counts were lower on the new Kui build in all 24 active pairs against both prior Kui and GPUI. CPU was lower in 16 of 24 pairs against prior Kui.

The tables use medians across launches. The startup number pools the first three rotations of each scene, 21 launches per build. The next callback arrived a median of 54.5 ms after the first on Kui, 56.7 ms on previous Kui and 34.5 ms on GPUI. Startup records the first view callback, which precedes visible presentation. RSS counts resident pages. Physical footprint includes charged graphics memory. Peak covers process lifetime through the end of timing. Electron has no comparable peak for its full process tree.

The full suite had [no callback intervals above 12.5 ms](../tools/ui-comparison/latency-cadence.csv) for previous Kui, Kui or GPUI across 4,300, 4,301 and 4,304 intervals respectively. The pooled p95 was 8.604, 8.605 and 8.353 ms. The table below takes the median of per-launch p95 values. The previous study saw long intervals on all three builds. A change between studies that also affects the unchanged control cannot be credited to the new code.

### Rechecking the dashboard and grid

The full suite’s dashboard and grid CPU medians rose over previous Kui despite lower instruction counts and two of three CPU pairs improving on each scene. A [second 36-launch comparison](../tools/ui-comparison/latency-load-recheck.csv) ran all six launch orders with a three-second measurement window. A compiler was present in only one of 28 periodic checks. All [raw launches](../tools/ui-comparison/latency-load-recheck.jsonl) and [callback intervals](../tools/ui-comparison/latency-load-cadence.csv) are included.

| Three-second run | Previous Kui | Kui | GPUI |
| --- | ---: | ---: | ---: |
| Dashboard CPU ms/update | 0.619 | 0.620 | 0.889 |
| Dashboard peak MiB | 154.35 | 153.56 | 154.54 |
| Dashboard gaps over 12.5 ms | 2/2,153 | 3/2,152 | 4/2,148 |
| Grid CPU ms/update | 1.303 | 1.272 | 7.515 |
| Grid peak MiB | 159.30 | 159.01 | 200.43 |
| Grid gaps over 12.5 ms | 6/2,149 | 3/2,152 | 0/2,156 |

The dashboard CPU medians were effectively tied between Kui versions. The new build used less CPU in four of six dashboard pairs and five of six grid pairs. All 12 improved on GPUI. GPUI still had fewer long grid intervals. The size of the grid peak saving varied from 2.39 MiB in the full suite to about 0.29 MiB in this recheck.

## Frame pacing at the display

GPUI’s tighter view callback intervals did not translate into a measurable advantage at presentation in this sample. The [same observer](../tools/ui-comparison/presentation/README.md) on disposable builds of all three renderers recorded [6,463 callbacks](../tools/ui-comparison/presentation/frames.csv) across 18 launches. Each launch contributed a three-second window. All recorded drawable timestamps were positive. The reported presentation interval p95 rounds to **8.340 ms** for all six rows. None of the normal suite measurements included this instrumentation.

| Text | Build | Submit p95 ms | Presentation p95 ms | Presentation gaps over 12.5 ms | Median submit to presentation ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Unchanged | Previous Kui | 8.654 | 8.340 | 2/1,075 | 32.004 |
| | Kui | 8.689 | 8.340 | 3/1,073 | 31.997 |
| | GPUI | 8.701 | 8.340 | 3/1,074 | 32.152 |
| Changing | Previous Kui | 8.687 | 8.340 | 4/1,073 | 31.968 |
| | Kui | 8.671 | 8.340 | 2/1,075 | 31.955 |
| | GPUI | 8.618 | 8.340 | 2/1,075 | 32.073 |

[Every long presentation gap](../tools/ui-comparison/presentation/gaps.csv) lasted about 16.67 ms. For all 16 events, the interval between submitting the previous frame and the affected one was 8.02–8.74 ms. The affected drawable then took about 40 ms to appear, up from about 32 ms. The next submission interval stayed below 9 ms. **The long submission interval appeared two frames later** in every case, on all three builds. This order is consistent with the compositor or GPU holding a drawable longer and the application subsequently waiting for a free one. It does not isolate either component as the cause.

The clocks measure the start of the presentation call sequence and Metal’s reported presentation time. They do not measure display scanout or input-to-photon time. The [pooled results](../tools/ui-comparison/presentation/pooled.csv) combine intervals within launches. The [individual traces](../tools/ui-comparison/presentation/summary.csv) show how few events separate the builds.

### Experiment kept out of production

The [direct wake-up pilot](../tools/ui-comparison/presentation/pilot/README.md) recorded the display tick, worker acquisition and Metal submission. It tried skipping one winit redraw when a drawable was already being acquired. In a quieter recheck, CPU fell 4.5% for changing text and 1.7% for unchanged text. Callback p95 rose slightly on both and the extra scheduling logic did not consistently reduce long intervals. The worker’s drawable-ready-to-submit p95 rose from 154 to 164 µs in the instrumented run. The final build keeps the existing event loop.

## What changed in Kui

**Short words.** The dashboard repeatedly shapes small numbers in a handful of styles. In the first allocation trace the stack passed through `ShapeWord::build` and `ShapeRunCache::lookup_text` for each newly retained word. The shape cache kept a separate string and a complete copy of the style for each value. This sits below Kui’s whole-label cache, so recycling the label still left many small allocations alive.

The [run cache](../crates/kui-core/vendor/cosmic-text/src/shape_run_cache.rs) now groups words with a uniform style by their complete default attributes. Each entry holds up to 15 UTF-8 bytes, the byte count and writing direction in 16 bytes. The byte count distinguishes embedded zeros from padding. Longer words and words with style spans keep the original keys. The same aging rules apply. Grouping can cost more for one-off styles because each distinct style gets a map. The tests cover style, direction, embedded zeros, multibyte boundaries and independent eviction.

**Unchanged labels.** The [glyph loop](../crates/kui-core/src/text.rs) pushes visible quads directly, using the same clip test as the rest of the painter. [Layout](../crates/kui-core/src/layout.rs) applies a leaf’s own sizing rules, then skips child distribution and positioning where there are no children. Empty scroll containers still update their content bounds and offsets. The unchanged workload formats all 25 labels and requests every frame as before.

**Metal.** A simple pass used to send 192 bytes per quad even with identity transforms and no inner clips. The [Metal renderer](../crates/kui-wgpu/src/metal/submit.rs) now sends the common 128-byte prefix. This saves 640,000 bytes per 10,000 quads in each active instance buffer. The [shader generator](../crates/kui-core/src/gpu/metal.rs) removes the matching vertex inputs and transform math. Transformed or otherwise complex passes retain the full record. Each buffer slot reuses one completion handler that signals when the GPU is finished with it.

**Font files.** The [deferred font source](../crates/kui-native/src/system/fonts/source.rs) shares one allocation with its worker state and holds a single face index inline. The worker can still keep a file alive during a load. On this Mac that eliminated 852 separate shared wrappers and 712 one-element arrays. After allowing for the larger shared object, the saving is 16,480 requested bytes before allocator rounding. Family names, file paths and the rest of the metadata needed for discovery stay available.

## Headless checks

[Ten alternating launch pairs](../tools/ui-comparison/latency-labels.csv) ran 340 measured frames per case after 60 warmups. Numbers are medians across launches. These clocks exclude windowing and rendering.

| Workload | Previous µs | Kui µs | Previous p95 µs | Kui p95 µs |
| --- | ---: | ---: | ---: | ---: |
| Unchanged | 11.45 | 10.45 | 13.35 | 12.35 |
| Changing | 49.80 | 44.55 | 61.70 | 55.60 |
| Forward and reverse edits | 80.15 | 75.15 | 111.80 | 106.75 |
| Mixed scripts | 76.65 | 73.15 | 84.15 | 80.50 |

All four fingerprints matched. A [second check](../tools/ui-comparison/latency-verify.csv) exercised 1,440 frames apiece for changing and unchanged labels, dashboard, queue and multilingual text. Cumulative hashes of geometry, colors, quad kinds and glyph texels agreed with the previous build at all 20 checkpoints. The renderer tests also compare direct Metal against wgpu pixel for pixel across alternating pipeline variants and atlas edits.

The release tests passed 798 cases across core, native, renderer, selected integration tests and the private shaper harness. Metal validation was enabled for the renderer. One test that modifies a disposable account’s personal dictionary stayed ignored.

## Where the tiny allocations came from

The [call-site trace](../tools/ui-comparison/stacks/attribution.csv) used fresh processes with macOS stack logging and counted live 1–64 byte records about three seconds into each launch. The [parser](../tools/ui-comparison/stacks/trace.py) walks the inverted call tree, credits the nearest matching frame once and leaves unrecognized stacks in “other.” These are live allocations, separate from allocation frequency, requested bytes or physical footprint.

| Call site or group | Previous idle | Kui idle | Previous dashboard | Kui dashboard |
| --- | ---: | ---: | ---: | ---: |
| `fontdb::FaceInfo::clone` | 5,270 | 5,270 | 5,270 | 5,270 |
| `fonts::source::Source::new` | 808 | 96 | 808 | 96 |
| `fonts::by_file` | 878 | 26 | 878 | 26 |
| `ShapeRunCache::lookup_text` | 56 | 1 | 1,814 | 1 |
| `NSApplication setMainMenu:` | 3,508 | 3,344 | 3,508 | 3,507 |
| `NSWindow initWithContentRect:` | 5,591 | 5,611 | 5,590 | 5,591 |
| wgpu indirect validation | 2,440 | 2,440 | 2,440 | 2,440 |
| Other unmatched stacks | 19,060 | 19,143 | 19,074 | 19,075 |
| **All sites including smaller groups** | **37,815** | **36,159** | **39,814** | **36,435** |

The two font-source sites and the word lookup account for 3,377 of the 3,379 fewer dashboard records. The corresponding GPUI totals were 26,661 at idle and 27,299 on the dashboard. The remaining gap spans library and OS work as well as Kui. For example, AppKit menu setup accounted for just one record on GPUI. Removing standard menus or disabling wgpu validation would change behavior. Neither was changed.

The [original trace](../tools/ui-comparison/stacks/README.md) splits the 5,270 face records into 1,823 family names, 1,335 PostScript names, 1,066 family arrays and 1,046 paths. They belong to the catalog retained after the scan. The allocation site’s name alone does not establish that a duplicate catalog is still alive. More than half of Kui’s idle records remain outside the named groups.

### Longer memory traces

The [memory runner](../tools/ui-comparison/memory.py) samples process memory, then enumerates live allocations with macOS `heap`. The following numbers come from a separate launch per build. Stack logging is off. The live heap includes system frameworks. Allocator pages, charged graphics memory and resident pages are measured separately.

| Scene | Build | Live allocations | Up to 64 B | Live MiB | Malloc Small MiB | Physical MiB at 12 s |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| [Dashboard](../tools/ui-comparison/latency-monitor-heap.csv) | Previous Kui | 74,676 | 55,467 | 11.99 | 17.02 | 155.30 |
| | Kui | 70,089 | 51,058 | 11.22 | 16.41 | 154.61 |
| | GPUI | 53,630 | 39,858 | 11.92 | 14.06 | 156.69 |
| [Changing text](../tools/ui-comparison/latency-text-heap.csv) | Previous Kui | 68,494 | 52,460 | 9.32 | 14.02 | 151.81 |
| | Kui | 66,647 | 50,575 | 9.16 | 13.81 | 151.80 |
| | GPUI | 51,997 | 39,256 | 10.41 | 12.16 | 157.03 |
| [Idle scene](../tools/ui-comparison/latency-idle-heap.csv) | Previous Kui | 67,336 | 52,088 | 8.64 | 13.14 | 37.11 |
| | Kui, redrawn | 65,756 | 50,482 | 8.62 | 13.50 | 145.74 |
| | GPUI | 51,801 | 39,170 | 10.23 | 11.94 | 38.48 |

The [dashboard](../tools/ui-comparison/latency-monitor-memory.csv) held 4,587 fewer live blocks relative to previous Kui. Of those, 4,409 were 64 bytes or smaller. Live bytes fell by 0.77 MiB. The [changing labels](../tools/ui-comparison/latency-text-memory.csv) held 1,847 fewer blocks and physical memory fell by only 0.016 MiB.

In the [first idle trace](../tools/ui-comparison/latency-idle-memory.csv), the new build held 37.50 MiB at eight seconds. Between eight and twelve seconds the view count jumped from 3 to 15 and the unmapped graphics charge rose from 1.48 to 105.48 MiB. The probe did not record the source of these redraws. The final point cannot represent an undisturbed idle window.

A [repeat launch of all three builds](../tools/ui-comparison/latency-idle-recheck.csv) stayed at 3, 3 and 2 view calls respectively from 2.1 to 12 seconds. At 12 seconds, Kui held **37.33 MiB**, above previous Kui’s 36.89 MiB and below GPUI’s 38.41 MiB. Its Malloc Small charge was 0.31 MiB above the previous build despite fewer live allocations. In the main suite the idle footprint rose 0.08 MiB and the unchanged-text peak rose 0.27 MiB over prior Kui. Reducing the number of blocks did not consistently reduce the memory charged to the process.

## Inside a frame

The statistics build measured the last 120 of 240 continuous frames in four alternating pairs. The figures below are the median of each launch’s median and p95. They cover view construction, layout, rendering and maintenance. Whole-process CPU also includes other threads and system work. These measurements were taken in separate launches.

| Time inside Kui in µs | Previous median | Kui median | Previous p95 | Kui p95 |
| --- | ---: | ---: | ---: | ---: |
| [Unchanged text](../tools/ui-comparison/latency-repeat-phases.csv) | 72.72 | 56.03 | 143.77 | 120.10 |
| [Changing text](../tools/ui-comparison/latency-text-phases.csv) | 109.45 | 116.93 | 155.10 | 161.60 |
| [Dashboard](../tools/ui-comparison/latency-monitor-phases.csv) | 168.24 | 125.61 | 255.73 | 201.60 |

On unchanged text, view time fell from 14.95 to 11.56 µs, layout from 15.63 to 10.97 µs and render time from 41.36 to 33.55 µs. On changing text, layout fell by 1.93 µs but view and render time increased. The headless and whole-process medians for changing text went in the opposite direction from this instrumented sample.

For [400 isolated worker wakes](../tools/ui-comparison/latency-wake.csv) the median worker-to-view delay was 46.0 µs previously and 46.25 µs now. The p95 was 80.5 and 84.5 µs respectively. These samples stop at view entry and were run separately from continuous animation.

## Desktop results

### CPU milliseconds per update

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 0.742 | 0.733 | 1.084 | 1.810 | 1.042 | 1.825 |
| Unchanged text | 0.697 | 0.677 | 0.701 | 0.823 | 0.999 | 0.618 |
| Dashboard | 0.507 | 0.571 | 0.923 | 0.847 | 0.889 | 2.171 |
| Queue | 0.668 | 0.613 | 0.794 | 1.131 | 0.997 | 1.958 |
| Multilingual | 0.871 | 0.849 | 1.629 | 1.745 | 1.388 | 3.051 |
| 10,000 cells | 1.470 | 1.589 | 8.182 | 2.705 | 3.198 | 16.611 |

### Peak physical footprint in MiB

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 145.78 | 145.86 | 147.07 | 222.95 | 247.19 | — |
| Changing text | 151.66 | 151.81 | 152.65 | 223.30 | 247.25 | — |
| Unchanged text | 151.22 | 151.49 | 152.76 | 222.95 | 246.89 | — |
| Dashboard | 153.27 | 153.13 | 154.72 | 225.03 | 251.28 | — |
| Queue | 153.05 | 153.16 | 153.70 | 227.22 | 251.02 | — |
| Multilingual | 153.72 | 153.56 | 159.11 | 225.44 | 251.88 | — |
| 10,000 cells | 161.52 | 159.13 | 200.58 | 227.02 | 268.00 | — |

### Physical footprint at the end of the sample in MiB

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 37.50 | 37.58 | 38.79 | 37.99 | 58.44 | 89.72 |
| Changing text | 151.62 | 151.78 | 152.61 | 222.92 | 242.09 | 251.52 |
| Unchanged text | 151.18 | 151.47 | 152.71 | 222.70 | 241.81 | 95.10 |
| Dashboard | 153.27 | 153.13 | 154.72 | 223.97 | 246.08 | 333.51 |
| Queue | 153.05 | 153.16 | 153.67 | 224.74 | 246.28 | 323.85 |
| Multilingual | 153.72 | 153.56 | 159.03 | 224.38 | 247.06 | 279.58 |
| 10,000 cells | 161.49 | 159.08 | 200.58 | 226.53 | 263.03 | 336.33 |

### Million retired instructions per update

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 2.000 | 1.943 | 7.220 | 18.119 | 4.807 | 9.049 |
| Unchanged text | 1.472 | 1.425 | 2.109 | 2.236 | 2.550 | 1.035 |
| Dashboard | 2.247 | 2.129 | 5.977 | 4.358 | 4.117 | 11.885 |
| Queue | 1.840 | 1.715 | 3.544 | 5.054 | 3.368 | 5.923 |
| Multilingual | 2.241 | 2.206 | 8.346 | 9.859 | 5.257 | 11.804 |
| 10,000 cells | 18.325 | 15.518 | 86.746 | 31.943 | 34.079 | 288.807 |

### Callback timing

| Scene | Previous Hz | Kui Hz | GPUI Hz | Previous p95 ms | Kui p95 ms | GPUI p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 119.93 | 119.97 | 119.95 | 8.473 | 8.529 | 8.352 |
| Unchanged text | 119.98 | 119.93 | 119.98 | 8.491 | 8.502 | 8.350 |
| Dashboard | 119.98 | 119.98 | 119.91 | 8.449 | 8.726 | 8.348 |
| Queue | 119.99 | 120.57 | 120.57 | 8.736 | 8.407 | 8.350 |
| Multilingual | 119.97 | 119.96 | 119.89 | 8.440 | 8.420 | 8.352 |
| 10,000 cells | 119.91 | 119.93 | 120.50 | 8.430 | 8.669 | 8.382 |

### Launch and resident memory

| Build | First view ms | Idle CPU % | Idle RSS MiB | Dashboard RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| Previous Kui | 150.39 | 0.035 | 94.48 | 96.47 |
| Kui | 150.11 | 0.031 | 94.50 | 96.17 |
| GPUI | 152.79 | 0.033 | 92.61 | 95.33 |
| iced | 138.73 | 0.031 | 94.53 | 95.89 |
| egui | 163.51 | 0.03 | 112.55 | 116.02 |
| Electron | 326.33 | 0.253 | 367.03 | 405.23 |
