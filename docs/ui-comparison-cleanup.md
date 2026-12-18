# Kui performance after the stability cleanup

18 December 2026 · Apple M3 Pro, 36 GB · macOS 27.2.1 · 120 Hz Retina · arm64 Rust 1.100.1 · AC power

[Raw results](../tools/ui-comparison/cleanup-run/) · [42 screenshots](../tools/ui-comparison/cleanup-run/screenshots/README.md) · [Reproduce](../tools/ui-comparison/README.md#post-cleanup-rerun) · [Stability changes](../tools/ui-comparison/README.md#stability-run-on-18-december-2026)

The measured cleanup build corresponds to `79227cb0`. The subsequent review tightened Metal eligibility, nearest sampling, deferred frame invalidation and caret cache accounting. The full CPU and memory results below predate those changes. The original Metal trace only observed the direct submission path, so a fallback could appear as a gap.

**The cleanup had little effect on overall CPU cost or frame pacing. Physical footprint increased slightly.** In 36 consecutive pairs, CPU per update rose 0.34%, callback p95 fell 0.28% and peak physical footprint rose 0.210 MiB. The peak increase appeared in 27 of 36 pairs and in 44 of 54 comparisons from the three-way runs. First view in the desktop suite moved from 158.08 to 158.66 ms, versus 162.35 ms for GPUI.

**Kui used less CPU per update than GPUI in all 48 active comparisons in the desktop, text and load suites.** The median paired advantage was 33.2%. GPUI had lower callback p95 in all 48, by a median 0.624 ms. Metal presentation p95 stayed close to one 120 Hz refresh period for all three builds. Kui had a lower peak and ending physical footprint than GPUI in 53 of 54 comparisons including idle.

**Including the extra idle and unchanged-text trials**, the full set gives the following median within-trial changes for cleaned Kui. Against previous Kui this includes the consecutive pairs. Against GPUI only three-way runs qualify. This weights each trial equally, so text is represented more often than the other scenes.

| Metric | vs previous Kui | vs GPUI | Cleaned Kui lower vs previous | Cleaned Kui lower vs GPUI |
| --- | ---: | ---: | ---: | ---: |
| CPU/update | −0.70% | −30.62% | 52/96 | 60/60 |
| Callback p95 | −0.012 ms | +0.574 ms | 56/96 | 2/60 |
| First view | −0.33 ms | −6.52 ms | 58/114 | 57/78 |
| RSS | +0.020 MiB | −0.185 MiB | 54/114 | 54/78 |
| Physical footprint | +0.205 MiB | −1.675 MiB | 21/114 | 77/78 |
| Peak physical footprint | +0.190 MiB | −1.700 MiB | 21/114 | 77/78 |

The peak increase appeared in 92 of 114 comparisons against previous Kui, with one tie. That is the clearest regression to track. Idle RSS was effectively tied. Unchanged text showed a small headless slowdown, but the windowed test did not show a consistent slowdown.

## Direct comparison against the previous release

To isolate the cleanup, the [paired run](../tools/ui-comparison/cleanup-run/paired.jsonl) launched both Kui releases back to back for three seconds each. Each scene had six pairs, with three in each launch order. If either launch was too busy, the harness retried both. Negative numbers favor the cleaned build.

| Scene | CPU/update change | Instructions/update change | Callback p95 change | Pairs using less CPU |
| --- | ---: | ---: | ---: | ---: |
| Changing text | +1.07% | +3.12% | +1.07% | 2/6 |
| Unchanged text | +2.62% | +0.89% | −0.24% | 2/6 |
| Service health | −0.36% | −1.28% | −0.80% | 3/6 |
| Build queue | −0.14% | +0.63% | −0.14% | 4/6 |
| Languages | −0.82% | −1.84% | −0.42% | 3/6 |
| Grid | −0.01% | −0.16% | −0.46% | 3/6 |
| **All 36 pairs** | **+0.34%** | **−0.16%** | **−0.28%** | **17/36** |

The median CPU difference was **+0.005 ms/update**. The middle half of paired percentage changes ranged from −3.20% to +3.19%. Changing text flipped direction between the three-way and consecutive runs. The cleanup's most consistent cost was physical memory. Peak rose by a median 0.210 MiB and ending footprint by 0.215 MiB. RSS moved by +0.030 MiB.

Callback p95 fell in 25 of 36 pairs. Across [all paired intervals](../tools/ui-comparison/cleanup-run/paired-cadence.csv), 45 of 12,885 exceeded 12.5 ms after cleanup versus 41 of 12,896 before (0.35% versus 0.32%). Long gaps were more frequent for both builds in this block than in the earlier three-way tests. Compare builds within the same block.

### Unchanged text recheck

The [12 extra trials](../tools/ui-comparison/cleanup-run/recheck/repeat.csv) ran the three releases in all six orders twice. Median CPU per update was 1.481 / 1.463 / 1.615 ms for **pre-cleanup Kui / cleaned Kui / GPUI**. Cleaned Kui used less CPU in eight of 12 comparisons with the previous build (median paired change −2.52%) and in all 12 with GPUI (−8.97%). Callback p95 was 8.560 / 8.470 / 8.407 ms. [Long intervals](../tools/ui-comparison/cleanup-run/recheck/repeat-cadence.csv) occurred 21 / 16 / 11 times.

Across the desktop, three-second, consecutive and follow-up runs, the 30 unchanged-text comparisons split 16–14 in favor of cleaned Kui on CPU. The two group medians were 1.3488 and 1.3492 ms/update. Absolute CPU levels moved between blocks for all three builds. The paired results do not establish a repeatable application-level slowdown.

## Desktop suite

The [main suite](../tools/ui-comparison/cleanup-run/suite.csv) covered 153 launches. Each cell reads **pre-cleanup Kui / cleaned Kui / GPUI**. Changing text, unchanged text and idle had six launches per build. Other scenes had three. Intervals run between markers emitted near the end of each view callback, after constructing the scene and before presentation.

| Scene | CPU ms/update | Callback p95 ms | RSS MiB | Physical footprint MiB |
| --- | ---: | ---: | ---: | ---: |
| Idle | — | — | 92.380 / 92.335 / 92.385 | 36.720 / 36.835 / 38.510 |
| Changing text | 1.524 / 1.561 / 2.329 | 9.037 / 8.940 / 8.383 | 93.110 / 93.020 / 92.810 | 151.270 / 151.385 / 152.705 |
| Unchanged text | 1.262 / 1.330 / 1.444 | 9.056 / 9.098 / 8.389 | 92.540 / 92.680 / 92.750 | 150.705 / 151.040 / 152.675 |
| Service health | 1.505 / 1.470 / 2.274 | 9.179 / 9.045 / 8.428 | 94.610 / 94.530 / 95.090 | 152.780 / 152.880 / 154.440 |
| Build queue | 1.506 / 1.377 / 1.910 | 9.097 / 9.042 / 8.414 | 94.670 / 94.750 / 94.500 | 152.840 / 153.130 / 153.810 |
| Languages | 1.660 / 1.669 / 2.643 | 8.815 / 8.862 / 8.425 | 98.390 / 98.200 / 103.450 | 153.410 / 153.380 / 158.910 |
| Grid | 3.184 / 3.119 / 6.316 | 9.034 / 9.115 / 8.354 | 97.230 / 97.360 / 140.500 | 159.520 / 159.770 / 199.470 |

Against pre-cleanup Kui, CPU favored the new build in 15 of 24 active comparisons with a median paired change of −1.28%. Callback p95 split 12–12. Against GPUI, cleaned Kui used less CPU and retired fewer instructions in all 24 comparisons. GPUI had lower callback p95 in every pair. The [callback traces](../tools/ui-comparison/cleanup-run/suite-cadence.csv) show zero intervals over 12.5 ms for all three builds in this batch.

Idle peak physical footprint measured 145.000 / 145.100 / 146.775 MiB. Across the 30 pairs, the new build used less RSS than pre-cleanup Kui 17 times and less than GPUI 19 times. The median paired change in peak and ending footprint was +0.160 MiB against previous Kui. Both were lower than GPUI in 29 of 30 comparisons.

### Other frameworks

| Build | First view ms | Idle RSS MiB | Idle physical MiB | Changing CPU ms/update | Unchanged CPU ms/update | Grid CPU ms/update |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Pre-cleanup Kui | 158.08 | 92.380 | 36.720 | 1.524 | 1.262 | 3.184 |
| Cleaned Kui | 158.66 | 92.335 | 36.835 | 1.561 | 1.330 | 3.119 |
| GPUI | 162.35 | 92.385 | 38.510 | 2.329 | 1.444 | 6.316 |
| iced | 148.72 | 94.270 | 37.630 | 3.386 | 1.916 | 3.745 |
| egui | 170.70 | 112.270 | 58.140 | 2.921 | 2.423 | 3.911 |
| Electron | 341.13 | 366.780 | 90.400 | 6.637 | 1.177 | 15.345 |

First view uses 21 launches per build from the first three rotations. It precedes display. Electron uses the sum over its process tree and ran the grid at 102.5 updates/s versus about 120 for the Rust apps. A simultaneous lifetime peak for its process tree is unavailable.

## Three-second runs

The [text](../tools/ui-comparison/cleanup-run/text.csv) and [load](../tools/ui-comparison/cleanup-run/load.csv) checks used all six launch orders per scene. Values are medians in **pre-cleanup Kui / cleaned Kui / GPUI** order.

| Scene | CPU ms/update | Callback p95 ms | RSS MiB | Peak physical MiB |
| --- | ---: | ---: | ---: | ---: |
| Changing text | 1.539 / 1.502 / 2.267 | 8.985 / 8.958 / 8.394 | 93.030 / 93.070 / 92.840 | 151.210 / 151.410 / 152.730 |
| Unchanged text | 1.289 / 1.318 / 1.467 | 8.968 / 9.025 / 8.392 | 92.475 / 92.525 / 92.760 | 150.650 / 150.875 / 152.675 |
| Service health | 1.553 / 1.545 / 2.357 | 8.935 / 8.940 / 8.422 | 95.155 / 95.155 / 95.265 | 153.280 / 153.525 / 154.640 |
| Grid | 2.956 / 2.971 / 6.386 | 9.050 / 9.066 / 8.354 | 97.315 / 97.385 / 140.675 | 159.555 / 159.785 / 200.400 |

All three builds sustained about 120 updates/s. Kui used less CPU than GPUI in every comparison here. The difference was smallest on unchanged text (10% below GPUI by group medians) and largest on the grid (53% below). GPUI still had lower callback p95 in all 24 comparisons. Every median peak above moved up slightly after cleanup.

## Idle memory recheck

The [extra three-second idle trials](../tools/ui-comparison/cleanup-run/recheck/idle.csv) used every launch order twice. All 36 windows stopped updating after warmup.

| Build | RSS median MiB | RSS range MiB | Ending physical MiB | Peak physical MiB | Idle CPU % of one core |
| --- | ---: | ---: | ---: | ---: | ---: |
| Pre-cleanup Kui | 92.375 | 92.27–92.59 | 36.905 | 145.185 | 0.074 |
| Cleaned Kui | 92.320 | 92.12–92.56 | 37.070 | 145.335 | 0.088 |
| GPUI | 92.370 | 92.17–92.48 | 38.700 | 146.970 | 0.074 |

The 0.050 MiB median RSS advantage over GPUI repeated, but it was only about three 16 KiB pages. Kui was lower in eight of 12 comparisons against GPUI and seven against previous Kui. Treat idle RSS as a near tie. Peak and ending physical footprint were lower than GPUI in all 12 comparisons and lower than the previous release in only two. The first-view medians shifted to 139.27 / 138.26 / 146.84 ms in this batch, more evidence that the 0.58 ms change in the desktop suite is small relative to launch variability.

Four independent [idle memory breakdowns](../tools/ui-comparison/cleanup-run/rss.csv) put cleaned Kui within 8 KiB of GPUI on median RSS. Relative to previous Kui, resident application code fell by 216 KiB, dirty small-allocation pages increased by 224 KiB and dirty stack pages by 72 KiB. The default allocator reported 19 KiB more live memory and 165 KiB more fragmentation. These are overlapping categories sampled at different times. Compared with GPUI, cleaned Kui had 1,394.5 KiB less live memory in the default allocator but 2,498.5 KiB more fragmentation. Eager indirect validation added 1,384 KiB to Kui's median RSS and stayed off in the release tests.

### Twelve-second memory probes

One launch per build and scene, sampled separately from the timing runs. Each cell reads **pre-cleanup Kui / cleaned Kui / GPUI**.

| Scene | RSS at 12 s, MiB | Physical at 12 s, MiB | Live blocks | Blocks up to 64 bytes |
| --- | ---: | ---: | ---: | ---: |
| [Idle](../tools/ui-comparison/cleanup-run/idle-memory.csv) | 92.312 / 92.359 / 92.422 | 36.860 / 37.126 / 38.751 | [64,165 / 64,231 / 51,726](../tools/ui-comparison/cleanup-run/idle-heap.csv) | 49,131 / 49,196 / 39,129 |
| [Changing text](../tools/ui-comparison/cleanup-run/text-memory.csv) | 93.328 / 93.000 / 93.000 | 151.689 / 151.548 / 154.985 | [65,116 / 65,003 / 51,947](../tools/ui-comparison/cleanup-run/text-heap.csv) | 49,255 / 49,239 / 39,259 |
| [Service health](../tools/ui-comparison/cleanup-run/monitor-memory.csv) | 96.141 / 95.938 / 95.656 | 154.267 / 154.282 / 156.954 | [68,611 / 68,287 / 53,259](../tools/ui-comparison/cleanup-run/monitor-heap.csv) | 49,747 / 49,645 / 39,871 |

Service health RSS rose from 94.469 MiB at 2.1 s to 95.938 MiB at 12 s on cleaned Kui. The corresponding changes were 94.297 to 96.141 on previous Kui and 95.422 to 95.656 on GPUI. Kui ended slightly above GPUI in RSS while retaining a lower physical footprint. A twelve-second trace cannot establish long-term memory growth.

The idle histogram gained 66 live blocks and 13,536 bytes versus previous Kui. The [separate allocation trace](../tools/ui-comparison/cleanup-run/attribution.csv) attributed 50 small records to `ShapeLine::build`, up from 25. The [one-span reservation](../crates/kui-core/vendor/cosmic-text/src/shape.rs) now covers ASCII labels. A smaller allocation can enter the ≤64-byte bucket without adding a new allocation. The idle histogram had 28 fewer 224-byte blocks. AppKit main-menu records were unchanged at 3,507. These snapshots do not identify a single cause of the physical footprint change.

The [font catalog census](../tools/ui-comparison/cleanup-run/catalog.csv) agreed across all 20 samples. Each indexed 686 families, made 27,509 allocation requests and retained 6,308 live allocations totaling 565,753 requested bytes. No reload changed the catalog.

## Callback timing and presentation

The [Metal observer](../tools/ui-comparison/cleanup-run/pooled.csv) measured three launches per workload per build, with a three-second observation window in each. Pooled presentation p95 was **8.334 ms** throughout, except for 8.336 ms on GPUI unchanged text. All reported timestamps were positive.

| Scene | Pre-cleanup Kui | Cleaned Kui | GPUI |
| --- | ---: | ---: | ---: |
| Changing text, gaps over 12.5 ms | 2 / 1,075 | 1 / 1,077 | 1 / 1,076 |
| Unchanged text, gaps over 12.5 ms | 0 / 1,077 | 1 / 1,076 | 0 / 1,077 |

The [five long presentation intervals](../tools/ui-comparison/cleanup-run/gaps.csv) each spanned about two refresh periods. The callback p95 gap to GPUI did not translate into a similar gap in display cadence. Observer builds include extra instrumentation and measure [Metal timestamps](../tools/ui-comparison/presentation/README.md), which cannot establish input latency.

All [400 worker wakes](../tools/ui-comparison/cleanup-run/wake.csv) arrived. Worker-to-view time was 141.75 µs before and 141.50 µs after cleanup, using the median of four run medians. In separate frame-stats builds, the median measured work per frame fell from 384 to 324 µs for [changing text](../tools/ui-comparison/cleanup-run/text-phases.csv), 227 to 213 µs for [unchanged text](../tools/ui-comparison/cleanup-run/repeat-phases.csv) and 470 to 444 µs for [service health](../tools/ui-comparison/cleanup-run/monitor-phases.csv). Each build had four trials of 120 frames per scene. These phases cover only part of total process CPU, and timings varied considerably between launches.

### Optional frame overlap

The [on/off trial](../tools/ui-comparison/cleanup-run/overlap.csv) flipped only `KUI_OVERLAP_FRAME` in the cleaned executable. Enabling overlap reduced callback p95 in all 20 pairs (median −3.02%), while CPU per update rose 1.40% overall. CPU fell 1.04% for changing text but rose 4.40% for unchanged text. [Intervals over 12.5 ms](../tools/ui-comparison/cleanup-run/overlap-cadence.csv) totaled 24 in each mode. This supports keeping overlap optional.

## Headless text and rendering checks

The [first ten trials](../tools/ui-comparison/cleanup-run/labels.csv), [second ten](../tools/ui-comparison/cleanup-run/recheck/labels-1.csv) and [final ten](../tools/ui-comparison/cleanup-run/recheck/labels-2.csv) give 30 alternating pairs. The probe builds 25 labels per frame, excluding windowing and the GPU. Values below are medians across runs. The last column compares each trial to its own baseline.

| Workload | Previous p50 µs | Cleaned p50 µs | Previous p95 µs | Cleaned p95 µs | Paired p50 change |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unchanged | 11.45 | 11.65 | 13.30 | 13.40 | +2.23% |
| New labels | 44.35 | 44.45 | 51.35 | 52.55 | +0.33% |
| Revisit | 73.20 | 72.65 | 108.40 | 106.70 | −0.41% |
| Mixed scripts | 67.85 | 68.75 | 78.60 | 78.35 | −0.57% |

Unchanged labels cost a median 0.25 µs more per frame within pairs. This is a small difference in a specific part of the update. It cannot explain a difference of tens of microseconds in the full application on its own.

Both releases matched on every text fingerprint, atlas size and cache size. All [20 rendering checkpoints](../tools/ui-comparison/cleanup-run/verify.csv) matched through frame 1,440. All 42 window captures passed the blank-content check. The idle and unchanged-text PNGs were byte-identical between the two Kui releases.

## Quiet-machine checks

The [main audit](../tools/ui-comparison/cleanup-run/audit.csv) accepted 338 windows after six retries. During the 237 timed launches including warmups, median estimated background CPU was 8.69% and maximum was 14.25%. The [release pairs](../tools/ui-comparison/cleanup-run/paired-audit.csv) accepted 37 pairs after three retries and the [overlap test](../tools/ui-comparison/cleanup-run/overlap-audit.csv) accepted all 21, each including one warmup pair.

The [extra labels](../tools/ui-comparison/cleanup-run/recheck/labels-audit.csv) accepted 40 launches after six retries. Both [idle](../tools/ui-comparison/cleanup-run/recheck/idle-audit.csv) and [unchanged text](../tools/ui-comparison/cleanup-run/recheck/repeat-audit.csv) accepted all 39 launches each, including warmups. Every accepted run passed the 15% preflight limit and compiler check. Timed launches had a 15% mean background CPU cap. Diagnostics had a 30% total CPU cap including the probe. The release summaries, cadence tables and Metal counts were regenerated from the raw data and matched.

## How to interpret the run

- **Baseline.** The saved pre-cleanup release executable and the rebuilt release ran on the same machine in this session. The [previous report](ui-comparison-footprint.md) provides historical context only. The scene definitions, examples and probe lockfile matched. The [reconstruction patch](../tools/ui-comparison/round8.patch) restores the pre-cleanup sources on top of rounds 1–7. The default leaves frame overlap off. GPUI 0.3.0 used the font-kit rasterizer.
- **Measurements.** The desktop suite used 1.5-second windows after warmup. The longer tests used three seconds. CPU per update divides process CPU time by actual callbacks per launch. Callback p95 uses the nearest rank of the intervals within one launch. Tables show medians across launches. Paired changes are medians of the changes within matching trials, so they can differ from ratios of the displayed medians. A lower value counts as a win and a tie does not.
- **Memory.** RSS counts resident pages. Physical footprint tracks memory charged to the process by macOS, including graphics allocations. Peak is lifetime peak physical footprint. The idle peak includes window creation. Differences of a few pages can change sign across launches.
- **Limits.** This is one machine and one display mode, with warm caches. The benchmark measures these sample applications. There was no preset regression threshold or guarantee of statistical equivalence.

### Release executables

| Build | SHA-256 |
| --- | --- |
| Pre-cleanup Kui | `ca1d05b32e3015a127bca7df36a3733bdd81863279057c4c63ed88653cd54aaa` |
| Cleaned Kui | `81f1f5c28072c2854cc44f7ba4708004365a1989cd8ad6f2a813598793e02b63` |
| GPUI | `718797ad6a1b4ba3d4af6b2a3bf4b2b02bec03d841f6dd25aeb471b40b8caead` |
