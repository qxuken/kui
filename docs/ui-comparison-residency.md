# Kui memory and update costs on Apple silicon

18 December 2026 · M3 Pro, 36 GB · macOS 27.2.1 · 120 Hz · Rust 1.100.1 release builds

[Post-cleanup measurements](ui-comparison-cleanup.md) · [Window captures](../tools/ui-comparison/cleanup-run/screenshots/README.md)

[Reproduce](../tools/ui-comparison/README.md#memory-and-update-rerun) · [All medians](../tools/ui-comparison/residency.csv) · [Raw launches](../tools/ui-comparison/residency.jsonl) · [Previous Metal study](ui-comparison-metal.md)

**Kui used less physical memory than GPUI at idle and at peak in six of seven workloads.** The idle and both text results held in all six matched trials per workload. The dashboard was the exception in all three trials, with a median peak of 155.38 MiB against GPUI’s 154.27 MiB. The queue lead was only 0.16 MiB. All seven peaks improved over the previous direct Metal build.

| Physical footprint, MiB | Previous Kui | Kui | Reduction | GPUI | Kui below GPUI |
| --- | ---: | ---: | ---: | ---: | ---: |
| Idle after settling | 43.82 | 37.51 | 14.4% | 38.34 | 0.83 |
| Peak opening an idle window | 156.09 | 145.79 | 6.6% | 146.60 | 0.81 |
| Peak changing 25 labels | 156.58 | 151.65 | 3.1% | 152.31 | 0.66 |
| Peak repeating 25 labels | 156.10 | 151.28 | 3.1% | 152.22 | 0.94 |

The clearest win was the 10,000-cell grid, where peak memory was 39.66 MiB below GPUI. **GPUI still used less idle RSS** (91.81 vs 94.49 MiB) and less idle CPU (0.027% vs 0.033% of a core). This distinction matters when comparing process monitors. Kui’s lower physical footprint comes largely from graphics memory.

Update throughput stayed near 119 Hz. Median wake latency increased by 5.5 µs. Kui used 43% less CPU per changing-text update than GPUI. The difference on unchanged text was 1.5%, within the observed variation. [Update timings](#did-update-performance-hold) include the results against the previous build and a separate wake test.

## Sources of the savings

**Window buffers.** Each 640 × 560 point window on the 2× display costs about 5.6 MiB per IOSurface. Forcing two drawables throughout could reduce active throughput to 111 Hz and push p95 past 16 ms. The [acquisition worker](../crates/kui-native/src/acquire.rs) now starts with two buffers, allows three during animation and drops back to two on the final frame. The next acquisition applies the lower cap. A window explicitly configured with one queued frame stays at two buffers. On an idle frame the worker waits up to 25 ms for surfaces to retire, then prefetches the spare. This timeout runs once off the UI thread. Input and scheduled wakes interrupt the wait immediately. The first redraw before the spare arrives may still have to wait for acquisition.

**Metal shader.** An isolated 1280 × 1120 render pass charged 105.48 MiB of unmapped graphics memory when clearing the target and 109.48 MiB when drawing with the general shader. Changing command queue capacity and turning off dual-source blending did not help. A [lighter variant](../crates/kui-core/src/gpu/shader.wgsl) brought the draw back to 105.48 MiB. It skips data used by inner clips, borders, segments, group pictures and shadows. [Selection](../crates/kui-wgpu/src/metal/submit.rs) checks eligibility and selects a shader in one walk over the pass. A single quad needing those effects can bring back the larger allocation. The regular wgpu path handles complex multi-pass content.

**Pipeline lifetime.** The [build step](../crates/kui-core/src/gpu/metal.rs) translates the same WGSL to Metal source ahead of launch. The device still compiles each selected pipeline on first use. Direct windows defer wgpu's shader, atlas texture and frame buffers until fallback or capture. This shifts some work to the first complex frame. The six-frame GPU test alternates the two Metal variants and compares pixels against wgpu, including a transparent clear, atlas edits and subpixel text.

**Heap allocations.** Sessions [share the installed font database](../crates/kui-core/vendor/cosmic-text/src/font/system.rs) until the first edit, which takes a private copy. A fresh [glyph run](../crates/kui-core/vendor/cosmic-text/src/shape.rs) allocates the measured glyph count and can still grow geometrically on later appends. The [deferred font loader](../crates/kui-native/src/system/fonts/source.rs) checks file revision and face indices once before publishing the bytes and no longer reserves duplicate metadata for every file. Isolated headless measurements of the database and glyph changes reduced live Rust allocations for 25 changing labels from 2.43 to 1.95 MB. The loader change separately saved 68,256 live bytes on this font collection. These measurements exclude AppKit and graphics resources.

### Physical memory at 12 seconds

The [idle trace](../tools/ui-comparison/residency-idle.csv) shows that one fewer surface saved 5.59 MiB. When the idle window first opened, the new shader also cut unmapped graphics by 4 MiB. Both versions had released most of that category by 2.1 seconds. In the [changing-label trace](../tools/ui-comparison/residency-memory.csv) both versions kept the third surface, and the shader saving lasted through the 12-second sample.

| macOS category, MiB | Idle previous | Idle Kui | Idle GPUI | Changing previous | Changing Kui | Changing GPUI |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| IOSurface | 16.78 | 11.19 | 11.19 | 16.78 | 16.78 | 16.78 |
| Unmapped graphics | 1.48 | 1.48 | 1.48 | 109.48 | 105.48 | 105.48 |
| IOAccelerator | 1.64 | 1.44 | 4.20 | 3.88 | 3.67 | 8.47 |
| Malloc Small | 14.09 | 13.47 | 11.84 | 15.06 | 14.03 | 12.11 |
| Total including other categories | 43.45 | 37.11 | 38.13 | 156.83 | 151.78 | 154.56 |

Small allocations fell by 0.63 MiB at idle and 1.03 MiB during text updates. GPUI still had a 1.63 MiB idle advantage in this category. Kui offset it with 2.77 MiB less in IOAccelerator charges. GPUI’s changing-text IOAccelerator charge varied from 6.44 to 9.95 MiB in this single run. Use the repeated launches above for comparing peaks. The totals are process footprint counters. Category breakdowns use macOS `footprint` dirty bytes and are rounded independently.

## Did update performance hold?

**Steady updates.** Across the six active workloads, Kui’s median throughput ranged from 118.65 to 119.32 updates/s. The largest p95 interval increase from the previous build was 0.07 ms. In 4,271 measured intervals, 25 exceeded 12.5 ms (0.59%), compared with 26 of 4,272 (0.61%) previously. GPUI delivered a more consistent cadence, with 7 of 4,294 intervals over that threshold (0.16%). These counts pool all active runs.

**CPU cost.** Median CPU per view update was below GPUI on all six workloads. Against previous Kui, changing labels rose from 0.471 to 0.496 ms and unchanged labels from 0.452 to 0.469 ms. In each case the new version took less CPU in four of the six matched trials. Taking the difference within each trial before computing the median gives reductions of 19 and 18 µs respectively. The new build ranged from 0.425 to 0.753 ms on changing text. Median instructions per update fell by 0.4% on changing text and 0.6% on unchanged text, while the grid retired 0.7% more instructions. The dashboard used 0.021 ms more CPU per update. Queue, multilingual and grid CPU medians all improved.

**Focused CPU recheck.** In a [separate 36-launch run](../tools/ui-comparison/residency-recheck.csv) with only the two Kui builds, changing text went from 0.435 to 0.436 ms, unchanged text from 0.483 to 0.385 ms, dashboard from 0.438 to 0.432 ms and multilingual from 0.477 to 0.495 ms. Across the [original](../tools/ui-comparison/residency.jsonl) and [additional](../tools/ui-comparison/residency-recheck.jsonl) trials, the new build used less CPU in 7 of 12 changing-text pairs and 9 of 12 unchanged-text pairs. Median paired savings were 7 and 23 µs respectively. CPU variation makes the size of any gain uncertain.

**Waking a parked window.** In [400 worker wakes](../tools/ui-comparison/residency-wake.csv), median latency to enter the view went from 90.75 to 96.25 µs and p95 from 113.5 to 122.5 µs. This is a residual 5.5 µs median increase after the initial 37 µs regression described below. The numbers are medians of four launch-level statistics per build. Wakes were spaced at least 40 ms apart, long enough for the spare drawable prefetch. Faster isolated wakes may still arrive during the 25 ms delay.

**Time inside Kui.** The instrumented builds recorded the last 120 of 240 frames per launch. On [changing text](../tools/ui-comparison/residency-phases.csv), the first four pairs showed a rise in median frame work from 152 to 189 µs. In the last pair alone, medians ranged from 110 to 380 µs. [Four more pairs](../tools/ui-comparison/residency-phases-recheck.csv) measured 160.8 to 161.5 µs. Across all eight pairs, the median moved from 160.6 to 163.4 µs and p95 from 189.1 to 196.1 µs. The render phase accounted for most of the median difference, rising from 57.2 to 60.2 µs. On [unchanged text](../tools/ui-comparison/residency-repeat-phases.csv), median frame work moved from 54.5 to 55.0 µs and p95 from 87.8 to 90.6 µs over four pairs. These timers exclude the wait for the next frame and some event-loop work. The results support similar steady throughput, with a small possible cost in CPU-side render time.

**Startup.** Across the first three rotations, the first view marker improved by 2.3 ms. The next callback took 23–59 ms on new Kui and 23–65 ms previously. Both builds clustered around 25 and 57 ms. Twelve of 21 new launches exceeded 40 ms between those callbacks, compared with eight previously. This gap includes platform startup work and varies enough that the first view alone cannot establish faster visible startup.

## All frameworks

The [dashboard](../tools/ui-comparison/cleanup-run/screenshots/README.md#service-health) contains 314 cells including 240 chart bars. The [queue](../tools/ui-comparison/cleanup-run/screenshots/README.md#build-queue) generates 14 visible jobs from 100,000 possible IDs. The [language preview](../tools/ui-comparison/cleanup-run/screenshots/README.md#language-preview) updates the suffix of 15 samples. The controls lay out 25 changing, repeated or idle worker labels and a grid of 10,000 individually laid-out cells.

### Peak physical footprint in MiB

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 156.09 | 145.79 | 146.60 | 222.52 | 246.39 | — |
| Changing text | 156.58 | 151.65 | 152.31 | 222.94 | 246.74 | — |
| Unchanged text | 156.10 | 151.28 | 152.22 | 222.58 | 246.49 | — |
| Dashboard | 160.36 | 155.38 | 154.27 | 224.61 | 251.00 | — |
| Queue | 157.80 | 153.28 | 153.44 | 226.70 | 250.77 | — |
| Multilingual | 158.16 | 153.50 | 158.52 | 224.97 | 251.56 | — |
| 10,000 cells | 166.22 | 159.92 | 199.58 | 226.47 | 270.30 | — |

### Physical footprint at the end of measurement in MiB

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 43.82 | 37.51 | 38.34 | 37.56 | 57.81 | 90.52 |
| Changing text | 156.57 | 151.64 | 152.30 | 222.55 | 241.88 | 246.33 |
| Unchanged text | 156.09 | 151.26 | 152.17 | 222.33 | 241.36 | 93.22 |
| Dashboard | 160.36 | 155.38 | 154.27 | 223.91 | 245.84 | 336.36 |
| Queue | 157.80 | 153.28 | 153.44 | 224.27 | 245.61 | 325.13 |
| Multilingual | 158.16 | 153.50 | 158.49 | 223.91 | 246.75 | 279.74 |
| 10,000 cells | 166.22 | 159.92 | 199.55 | 226.00 | 262.31 | 333.83 |

### Process CPU milliseconds per view update

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 0.471 | 0.496 | 0.870 | 1.669 | 0.845 | 1.845 |
| Unchanged text | 0.452 | 0.469 | 0.476 | 0.630 | 0.746 | 0.360 |
| Dashboard | 0.522 | 0.543 | 0.833 | 0.836 | 0.808 | 1.997 |
| Queue | 0.438 | 0.416 | 0.588 | 0.842 | 0.728 | 1.469 |
| Multilingual | 0.679 | 0.664 | 1.289 | 1.277 | 1.042 | 2.538 |
| 10,000 cells | 1.352 | 1.262 | 7.088 | 2.700 | 2.698 | 15.910 |

### Update rate and p95 callback interval

| Scene | Previous Kui, Hz | Kui, Hz | GPUI, Hz | Previous Kui, ms | Kui, ms | GPUI, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 119.22 | 119.32 | 119.91 | 8.66 | 8.55 | 8.55 |
| Unchanged text | 119.15 | 118.96 | 119.96 | 8.58 | 8.65 | 8.57 |
| Dashboard | 119.25 | 119.29 | 119.98 | 8.60 | 8.65 | 8.64 |
| Queue | 119.28 | 118.65 | 119.87 | 8.65 | 8.58 | 8.75 |
| Multilingual | 119.29 | 119.32 | 119.95 | 8.67 | 8.67 | 8.64 |
| 10,000 cells | 119.29 | 119.17 | 119.89 | 8.71 | 8.63 | 8.57 |

### First view, idle CPU and resident memory

| Framework | First view, ms | Idle CPU, % of one core | Idle RSS, MiB | Changing text RSS, MiB |
| --- | ---: | ---: | ---: | ---: |
| Previous Kui | 148.1 | 0.034 | 95.31 | 95.84 |
| Kui | 145.8 | 0.033 | 94.49 | 94.84 |
| GPUI | 146.1 | 0.027 | 91.81 | 92.01 |
| iced | 130.3 | 0.028 | 93.95 | 94.45 |
| egui | 155.6 | 0.033 | 111.73 | 112.70 |
| Electron | 312.4 | 0.242 | 366.67 | 387.09 |

## How the wake test changed the design

The [first complete run](../tools/ui-comparison/preliminary/residency.csv) used two idle drawables and stopped prefetching while idle. It cut median idle footprint from 43.77 to 36.97 MiB, but the [worker wake test](../tools/ui-comparison/preliminary/residency-wake.csv) found a consistent delay. The median time from worker notification to view entry rose from 83.5 to 120.3 µs. That prompted the interruptible spare prefetch. The final build also combines the two scans of the display list used to choose the shader.

CPU measurements varied substantially on this machine. In the first build's [two-build recheck](../tools/ui-comparison/preliminary/residency-recheck.csv), changing-label CPU was 0.531 → 0.534 ms, identical-label CPU was 0.463 → 0.485 ms, dashboard CPU was 0.542 → 0.538 ms and multilingual CPU was 0.554 → 0.584 ms. This diagnostic targeted the four workloads whose medians had risen in the first run. All headline results use a fresh complete run after the final changes.

## Reading these numbers

The [suite](../tools/ui-comparison/suite.py) launched one app at a time. Six warmups preceded three rotations of all six builds over seven scenes. The preceding Metal build, new Kui and GPUI ran three more reverse rotations for changing, repeated and idle labels, covering all six launch orders. The 153 measured launches use the same probe sources. GPUI 0.3.0 passed the macOS glyph rasterization check before timing. The other probes use Kui alpha.91, iced 0.14, eframe 0.38.1 and Electron 45.8.2. The runner captured the exact process window at the end of the third rotation after measurements stopped. The 1280 × 1120 content areas of the idle and unchanged-text windows each had zero differing pixels between the two Kui builds.

After the first view marker, each run warms up for 600 ms and measures 1.5 seconds. Peak means macOS lifetime physical footprint through the end of that interval, including startup. Idle means no requested animation and uses the same timing. Physical footprint includes graphics charges. RSS is a separate measure. Electron's footprint and CPU sum its active process tree. Individual helper peaks occur at different times, so its peak is left blank. The [separate 12-second traces](../tools/ui-comparison/memory.py) sample one process per build and scene and should not be used to infer long-session growth.

Most columns show the median of launch-level results. The first-view column pools only the first three launches per scene to weight each workload equally. CPU per update covers the entire process tree. Update intervals are between view callbacks, and p95 is computed within each run first. Neither the first marker nor the callback cadence measures physical presentation. Other work on the Mac varied during testing. Small differences on this display may change on another system or with a different mix of effects and fonts.
