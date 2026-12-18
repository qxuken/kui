# Kui desktop memory and frame pacing

18 December 2026 · M3 Pro, 36 GB, AC power · macOS 27.2.1 · 120 Hz · arm64 Rust 1.100.1 release builds

[Newer allocation and presentation results](ui-comparison-latency.md)

[Reproduce the study](../tools/ui-comparison/README.md#heap-dashboard-and-pacing-rerun) · [Results](../tools/ui-comparison/pacing.csv) · [Raw trials](../tools/ui-comparison/pacing.jsonl) · [Previous study](ui-comparison-residency.md)

**Kui recorded lower peak physical memory than GPUI in all seven workloads, including the dashboard.** The highest Kui peak was below the lowest GPUI peak in each workload. Kui used less CPU per update in 23 of 24 active pairs and had lower medians in all six active scenes. **GPUI had tighter callback timing** and lower idle RSS.

| Metric | Prior Kui | Kui | GPUI |
| --- | ---: | ---: | ---: |
| Idle physical footprint, MiB | **37.04** | 37.06 | 38.17 |
| Dashboard peak, MiB | 155.30 | **152.77** | 154.03 |
| Dashboard CPU per update, ms | **0.592** | 0.603 | 0.870 |
| Changing text CPU per update, ms | **0.589** | 0.604 | 0.917 |
| Unchanged text CPU per update, ms | **0.498** | 0.502 | 0.536 |
| Pooled callback intervals above 12.5 ms | 0.96% | 0.75% | **0.47%** |
| Pooled p95 callback interval, ms | 8.588 | 8.588 | **8.376** |

The biggest improvement over previous Kui was the dashboard, down 2.53 MiB at peak. Dashboard peaks ranged from 152.52 to 152.89 MiB on Kui and 154.00 to 154.31 MiB on GPUI. Six of seven peak medians improved on previous Kui. Idle peak increased 0.02 MiB, within the variation across launches.

Some wins are much narrower than the medians suggest. For unchanged text GPUI ranged from 151.92 to 159.92 MiB, compared with 150.75 to 150.84 MiB on Kui. The narrowest separation was changing text, 151.55 MiB at Kui’s highest versus 152.03 MiB at GPUI’s lowest. These are observations on one Mac, and the longer traces below use separate launches.

## Why memory changed

**Font discovery.** The [native font loader](../crates/kui-native/src/system/fonts.rs) used to build a second database while keeping the scanned one alive. It now replaces each validated file face in place and discards invalid ones afterwards to preserve fallback order. The deferred loader and the source table share a path. Each file keeps only its actual face indices. In eight alternating headless runs per workload, the median dirty charge for small allocations fell by 168 KiB at idle, 232 KiB on changing labels and 224 KiB on the dashboard. These are isolated results before the text and atlas changes.

**Counters.** The service dashboard lays out 314 cells, including 240 chart bars. It updates different counters every third or fourth frame. The [text cache](../crates/kui-core/src/text.rs) previously recycled storage only for consecutive misses. A number could stay unchanged for a few frames or carry several digits and miss out on recycling. Kui now checks when the previous value was replaced, keeps recent layouts available and recycles storage for older numeric values. The full text and style still determine cache hits.

The [first longer check](../tools/ui-comparison/pacing-verify-intermediate.csv) found a second source of growth. Independent counters reaching the same number looked like an animation returning to an old value. A [three-counter test](../crates/kui-core/tests/text_budget.rs) exceeded six cached layouts on frame 22. Kui now uses the display slot as part of the revisit hint for all-digit labels. Scrolling text keeps its position-independent history, and genuinely cyclic counters in the same slot can still graduate to the normal cache.

| Dashboard, estimated text cache in MiB | Frame 240 | Frame 720 | Frame 1,440 |
| --- | ---: | ---: | ---: |
| Previous Kui | 4.39 | 5.41 | 7.54 |
| Counter recycling | 0.81 | 2.27 | 5.69 |
| With per-slot numeric history | 0.81 | 0.82 | 2.07 |

The [final check](../tools/ui-comparison/pacing-verify.csv) shows a 72.5% reduction in estimated text cache at frame 1,440. The cache still grows over this interval. These figures are the core’s own budget estimates, separate from the OS footprint measurements.

**Glyph storage.** A full 256 × 256 RGBA page used to grow straight to 512 × 512. On a well-packed page with mixed shelf heights, [the atlas](../crates/kui-core/src/atlas.rs) now tries 384 × 384 first. That saves 448 KiB for the CPU page and another 448 KiB for the Metal texture if the set fits there. All existing coordinates stay valid. An early trial also took the intermediate step on fragmented, multilingual pages, where it increased peak footprint. The final policy skips that step below 75% occupancy, for uniform shelves and for large inputs. Under rapid turnover a 384 page grows to 512.

### Memory at 12 seconds

The standard timing window ends 2.1 seconds after the first view. Here each workload uses one separate launch per build to track how memory changes afterwards.

| Physical footprint, MiB | Prior Kui | Kui | GPUI |
| --- | ---: | ---: | ---: |
| [Dashboard](../tools/ui-comparison/pacing-monitor-memory.csv), 2.1 s | 154.99 | 153.06 | 161.99 |
| Dashboard, 12 s | 161.53 | 154.83 | 160.14 |
| [Idle](../tools/ui-comparison/pacing-idle-memory.csv), 12 s | 36.89 | 36.80 | 38.08 |
| [Changing text](../tools/ui-comparison/pacing-text-memory.csv), 12 s | 151.49 | 153.20 | 155.78 |

Dashboard growth between these samples fell from 6.54 to 1.77 MiB. At 12 seconds Malloc Small accounted for 6.19 MiB of the 6.70 MiB difference between the two Kui builds. IOAccelerator fell by 0.44 MiB, consistent with the smaller atlas.

The longer changing-text sample ended 1.72 MiB above prior Kui. The unmapped graphics and IOAccelerator categories accounted for 1.64 MiB of that difference. The 12-second changing-text peak was 157.38 MiB versus 151.49 previously and 159.92 for GPUI. A single longer trace should not be taken as evidence that all active memory improved.

### Small allocations

The [memory probe](../tools/ui-comparison/memory.py) records dirty memory with macOS `footprint` and then asks `heap` to enumerate live allocations. Counts include framework and platform objects. Live bytes exclude unused space in allocator pages. Each link gives the exact histogram for that workload.

| Workload | Build | Live allocations | Live bytes, MiB | Allocations ≤256 B | Malloc Small, MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Dashboard](../tools/ui-comparison/pacing-monitor-heap.csv) | Prior Kui | 82,966 | 15.63 | 74,096 | 23.22 |
|  | Kui | 73,617 | 11.79 | 67,359 | 17.03 |
|  | GPUI | 53,512 | 11.93 | 49,642 | 14.12 |
| [Idle](../tools/ui-comparison/pacing-idle-heap.csv) | Prior Kui | 67,974 | 8.68 | 64,898 | 13.45 |
|  | Kui | 67,035 | 8.63 | 63,952 | 13.34 |
|  | GPUI | 51,585 | 10.21 | 48,551 | 11.94 |
| [Changing text](../tools/ui-comparison/pacing-text-heap.csv) | Prior Kui | 69,151 | 9.36 | 65,575 | 14.06 |
|  | Kui | 68,343 | 9.48 | 64,722 | 14.09 |
|  | GPUI | 51,811 | 10.40 | 48,703 | 12.02 |

The dashboard holds 9,349 fewer allocations than previous Kui. Idle savings were much smaller, with 939 fewer allocations and 0.11 MiB less in Malloc Small. Changing text held 808 fewer allocations, but Malloc Small rose 0.03 MiB. At idle Kui uses 1.41 MiB more Malloc Small memory than GPUI and 2.77 MiB less IOAccelerator memory.

Of Kui’s 15,450 additional live allocations relative to GPUI at idle, 12,683 are in the 16, 32, 48 and 64 byte bins. Together these four sizes explain 82% of the excess count. They cannot identify the owning code. GPUI held more live heap bytes overall at idle, despite using fewer blocks.

## Where the time goes

**Worker wakes.** An isolated worker request used to ask AppKit to recompute the standard window frame. [Kui now reuses the zoom reading](../crates/kui-native/src/pane.rs) for a pure worker wake as it does for uninterrupted animation. Geometry changes invalidate it. Mixed events and OS redraws query AppKit again.

Across [400 worker wakes](../tools/ui-comparison/pacing-wake.csv), median worker-to-view time fell from 86.5 to 47 µs (46%) and p95 from 107.5 to 60.5 µs. Time from the event handler to view entry fell from 63.5 to 25 µs. All four launch pairs improved. The example waits for an acknowledgement and then 40 ms before the next request. The figures are medians of per-launch statistics on the two Kui builds. They exclude rendering and presentation.

**Drawable availability.** In one instrumented trial the display link kept firing normally, but a late drawable preceded each long gap between frame submissions after startup. An experiment moved view construction ahead of drawable acquisition. Its view callback p95 improved by about 0.25 ms, while long submission intervals rose from 5 to 8 out of 953, and changing-text peak rose by roughly 6 MiB. The experiment was rejected. Loading a precompiled Metal library in a separate trial yielded no consistent physical memory saving in real windows.

A second experiment drained temporary Metal objects and released the current drawable earlier. The [first full run and longer text trials](../tools/ui-comparison/early-release/README.md) exposed more long intervals for changing labels. In [four isolated pairs](../tools/ui-comparison/early-release/lifetime-cadence.csv), early release had more long intervals in every changing-text pair, 15 of 1,277 in total versus 7 of 1,287 with the previous lifetime. The final build retains the previous drawable lifetime. All headline measurements and screenshots come from a fresh suite after reverting that change.

**Pacing.** In the full suite, long callback intervals fell from 41 of 4,258 to 32 of 4,269. The two text workloads together went from 27 to 17 long intervals. Dashboard and queue each had a few more. GPUI saw 20 of 4,283 across the six active workloads and had the lower p95 in all six. The new Kui build delivered 119.24–119.72 callbacks/s at the median. The largest p95 increase over prior Kui was 0.025 ms. The pooled p95 was unchanged.

**CPU cost.** Median CPU per changing and unchanged text update was 34% and 6% below GPUI, respectively. Against previous Kui, the two medians rose by 15 and 4 µs. Pairing the launches by rotation before calculating the median gives a 2 µs increase and a 4 µs decrease. Dashboard CPU rose by 11 µs at the median, though two of three pairs improved. Queue CPU fell 20 µs. Grid and language preview changed by at most 1 µs.

**Startup.** The first callback took 0.83 ms longer than prior Kui and arrived 0.63 ms before GPUI across the first three rotations. Median time from the first callback to the next was 60.7 ms on prior Kui, 58.1 ms on current Kui and 35.9 ms on GPUI. Those markers capture only part of visible launch behavior.

**Longer text trials.** A [36-launch recheck](../tools/ui-comparison/pacing-text-recheck.csv) doubled the timed interval to three seconds and covered all six launch orders of prior Kui, new Kui and GPUI. The [individual trials](../tools/ui-comparison/pacing-text-recheck.jsonl) and [interval counts](../tools/ui-comparison/pacing-text-cadence.csv) show why a single suite is insufficient to claim no regressions.

| Workload | Prior Kui | Kui | GPUI |
| --- | ---: | ---: | ---: |
| Changing text, CPU ms/update | 0.527 | 0.513 | 0.851 |
| Changing text, updates/s | 118.50 | 119.32 | 119.60 |
| Changing text, intervals over 12.5 ms | 25/2,129 | 16/2,140 | 11/2,139 |
| Unchanged text, CPU ms/update | 0.456 | 0.471 | 0.482 |
| Unchanged text, updates/s | 119.28 | 118.44 | 119.78 |
| Unchanged text, intervals over 12.5 ms | 12/2,142 | 27/2,130 | 9/2,146 |

The changing-text CPU difference reversed direction in the longer run, with each Kui build leading in three pairs. Changing text also had fewer long intervals on new Kui in both suites. **Unchanged text remains a concern.** Its CPU cost rose 3.3% over prior Kui in the longer test, increasing in five of six pairs. It had more long intervals in this test and fewer in the full suite. The lead over GPUI on unchanged CPU is small and inconsistent across individual trials.

**Instrumented frame work.** These separate builds time the last 120 of 240 continuous frames in four alternating pairs. The view, layout, submission and maintenance clocks omit the wait for a frame and some event-loop work. Median time inside Kui fell for the dashboard and unchanged text. Changing text rose by less than 1 µs. The whole-process CPU medians above include all threads and operating system overhead.

| Work per frame, µs | Prior median | Kui median | Prior p95 | Kui p95 |
| --- | ---: | ---: | ---: | ---: |
| [Dashboard](../tools/ui-comparison/pacing-monitor-phases.csv) | 162.62 | 154.66 | 211.37 | 200.42 |
| [Changing text](../tools/ui-comparison/pacing-text-phases.csv) | 156.01 | 156.74 | 191.15 | 196.94 |
| [Unchanged text](../tools/ui-comparison/pacing-repeat-phases.csv) | 89.41 | 76.10 | 117.60 | 104.50 |

## Desktop results

### Peak physical footprint in MiB

| Scene | Prior Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 145.32 | 145.34 | 146.44 | 222.22 | 246.50 | — |
| Changing text | 151.41 | 151.38 | 153.27 | 222.83 | 252.28 | — |
| Unchanged text | 150.93 | 150.80 | 159.76 | 222.33 | 246.47 | — |
| Dashboard | 155.30 | 152.77 | 154.03 | 227.94 | 256.09 | — |
| Queue | 152.92 | 152.63 | 160.94 | 224.16 | 250.78 | — |
| Multilingual | 153.02 | 152.92 | 158.45 | 228.67 | 251.49 | — |
| 10,000 cells | 160.52 | 159.88 | 199.45 | 226.31 | 267.89 | — |

### Physical footprint after warmup and measurement in MiB

| Scene | Prior Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 37.04 | 37.06 | 38.17 | 37.25 | 57.64 | 89.32 |
| Changing text | 151.36 | 151.36 | 153.25 | 222.44 | 241.64 | 245.86 |
| Unchanged text | 150.84 | 150.79 | 159.76 | 222.08 | 241.22 | 99.46 |
| Dashboard | 155.30 | 152.77 | 154.03 | 224.45 | 245.39 | 336.21 |
| Queue | 152.92 | 152.63 | 160.91 | 223.63 | 245.25 | 323.57 |
| Multilingual | 153.02 | 152.92 | 158.44 | 224.72 | 246.59 | 278.74 |
| 10,000 cells | 160.47 | 159.83 | 199.41 | 225.81 | 262.66 | 336.47 |

### CPU milliseconds per view update

| Scene | Prior Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 0.589 | 0.604 | 0.917 | 1.795 | 1.101 | 2.148 |
| Unchanged text | 0.498 | 0.502 | 0.536 | 0.643 | 0.769 | 0.431 |
| Dashboard | 0.592 | 0.603 | 0.870 | 0.907 | 0.995 | 2.287 |
| Queue | 0.528 | 0.508 | 0.811 | 0.911 | 0.848 | 1.827 |
| Multilingual | 0.607 | 0.607 | 1.328 | 1.433 | 1.086 | 2.652 |
| 10,000 cells | 1.348 | 1.349 | 7.532 | 2.618 | 3.082 | 16.438 |

### Update rate and p95 callback interval

| Scene | Prior Kui, Hz | Kui, Hz | GPUI, Hz | Prior Kui, ms | Kui, ms | GPUI, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 118.97 | 119.29 | 119.97 | 8.585 | 8.601 | 8.351 |
| Unchanged text | 119.23 | 119.32 | 119.93 | 8.550 | 8.559 | 8.351 |
| Dashboard | 119.98 | 119.33 | 117.84 | 8.639 | 8.601 | 8.422 |
| Queue | 119.11 | 119.31 | 119.97 | 8.567 | 8.581 | 8.350 |
| Multilingual | 119.18 | 119.24 | 119.87 | 8.560 | 8.585 | 8.353 |
| 10,000 cells | 119.97 | 119.72 | 119.99 | 8.575 | 8.580 | 8.379 |

### Long intervals and pooled p99

| Scene | Prior Kui, long | Kui, long | GPUI, long | Prior Kui, p99 ms | Kui, p99 ms | GPUI, p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 13/1062 | 9/1066 | 5/1071 | 16.339 | 8.973 | 8.589 |
| Unchanged text | 14/1061 | 8/1067 | 0/1076 | 16.241 | 8.77 | 8.457 |
| Dashboard | 2/535 | 3/534 | 7/530 | 8.826 | 8.695 | 16.692 |
| Queue | 4/533 | 6/531 | 5/533 | 8.857 | 16.289 | 9.546 |
| Multilingual | 5/533 | 4/534 | 1/537 | 9.337 | 8.773 | 8.372 |
| 10,000 cells | 3/534 | 2/537 | 2/536 | 8.678 | 8.681 | 8.499 |

### Startup, idle CPU and resident memory

| Build | First view, ms | Idle CPU, % of one core | Idle RSS, MiB | Dashboard RSS, MiB |
| --- | ---: | ---: | ---: | ---: |
| Prior Kui | 137.77 | 0.029 | 94.20 | 98.72 |
| Kui | 138.60 | 0.028 | 94.30 | 96.14 |
| GPUI | 139.23 | 0.024 | 91.84 | 94.62 |
| iced | 126.15 | 0.029 | 93.84 | 96.30 |
| egui | 145.32 | 0.029 | 111.89 | 115.45 |
| Electron | 311.38 | 0.251 | 368.64 | 407.30 |

## How to read the measurements

[The runner](../tools/ui-comparison/suite.py) launches one app at a time, with a 640 × 560 point content area at 2×. The previous Kui build already uses the direct Metal path and adaptive buffering. The other builds are GPUI 0.3.0 with its macOS glyph rasterization check, iced 0.14, eframe 0.38.1 and Electron 45.8.2. The suite discards one warmup per build and runs three rotations of all six builds on seven workloads. Three reverse rotations on idle, changing and unchanged text for both Kui builds and GPUI complete 153 measured launches.

After the first view, each app warms up for 600 ms. The measurement lasts 1.5 seconds. The startup column gives the median of the first three trials per workload, 21 per build. Other columns are per-workload medians across trials, with p95 calculated within each launch first. [Pooled interval statistics](../tools/ui-comparison/pacing-cadence.csv) instead count every callback interval, including those longer than 12.5 ms, one and a half refresh periods. Neither callback times nor GPU submission times measure physical scanout.

CPU and footprint include active helper processes. Peak is the macOS lifetime physical footprint through the end of measurement, including startup. A lifetime peak for the entire Electron process tree is unavailable. RSS, physical footprint including GPU charges, and the dirty pages charged to Malloc Small measure different things. Each 12-second trace uses a separate launch per build. It can reveal growth hidden in the short runs, but cannot establish long-session behavior. Small differences can change with machine load, display and font collection.

## Output and tests

The [headless probe](../tools/ui-comparison/kui/examples/verify.rs) ran the desktop view for 1,440 frames each on changing labels, unchanged labels, the dashboard, the queue and the language preview. Cumulative hashes of quad kinds, geometry, colors and sampled glyph texels matched the previous build in all five scenes at all four checkpoints. This checks content independently of window timing. The GPU can still introduce differences.

A [second headless test](../tools/ui-comparison/pacing-labels.csv) ran ten alternating launch pairs, with 340 timed frames after 60 warmups. Median changing-label work went from 50.65 to 50.15 µs, repeated labels from 11.6 to 11.5 µs and forward-then-reverse edits from 90.8 to 85.7 µs. Mixed scripts went from 77.15 to 77.0 µs. All four glyph fingerprints matched.

The release test run passed 756 tests across core, native and renderer libraries and selected integration suites with Metal validation enabled. The personal dictionary test was intentionally skipped. Window-specific screenshots were taken after timing ended on the third rotation. The runner rejected blank captures. The 1280 × 1120 content areas for the idle and unchanged-label windows matched pixel for pixel between Kui versions. All 42 captures showed rendered content.
