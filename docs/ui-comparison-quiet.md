# Kui and GPUI under measured background load

18 December 2026 · MacBook Pro M3 Pro, 36 GB, AC · macOS 27.2.1 · 120 Hz · arm64 Rust 1.100.1

[Newer results on idle RSS, frame pacing and CPU costs](ui-comparison-footprint.md)

[Reproduce](../tools/ui-comparison/README.md#quiet-rerun) · [All frameworks](../tools/ui-comparison/quiet-run/steady/suite.csv) · [Raw launches](../tools/ui-comparison/quiet-run/steady/suite.jsonl) · [Previous build](ui-comparison-latency.md)

**On the quietest pass, Kui beat GPUI in all 24 active CPU comparisons and all 30 comparisons of peak and ending physical footprint.** GPUI retained a 0.44 MiB idle RSS advantage and tighter view callbacks in every active pair. The two frameworks delivered very similar display intervals in a separate Metal trace.

**The main improvement over previous Kui was memory.** Idle RSS fell by 1.34 MiB. In the desktop suite the new build reduced RSS in all 30 pairs, reduced peak and ending footprint in 28 each, and split CPU wins 12–12. Neither text case consistently improved across runs. The [paired recheck](#consecutive-launches-under-a-tighter-limit) found a median CPU change of −0.42% over six workloads. Small per-scene regressions remain possible.

## Quiet desktop results

This pass repeated all 153 desktop launches and both sets of three-second runs after the other builds subsided. It used a stricter limit of 15% background CPU. The [first pass](#first-pass-during-quiet-intervals) used 20% and included substantially more retries. Both datasets are preserved. Compare builds in the same batch, as both Kui versions recorded very different CPU times between batches.

| Build | First view ms | Idle physical MiB | Changing text CPU ms/update | Unchanged CPU ms/update | Grid CPU ms/update |
| --- | ---: | ---: | ---: | ---: | ---: |
| Previous Kui | 176.01 | 37.260 | 1.378 | 1.277 | 2.913 |
| Kui | 168.81 | 36.985 | 1.349 | 1.250 | 2.895 |
| GPUI | 176.62 | 38.485 | 2.086 | 1.412 | 6.473 |
| iced | 162.69 | 37.630 | 3.117 | 1.723 | 3.634 |
| egui | 183.16 | 57.700 | 2.448 | 2.003 | 3.878 |
| Electron | 347.70 | 89.580 | 6.336 | 1.211 | 15.342 |

Startup measures process launch to the first view marker with warmed caches. The startup column gives each scene equal weight across 21 launches per build. Iced reached the first view earliest. Electron used the least CPU on unchanged text. Its grid reached a median of about 103 updates/s, compared with about 120 for the Rust apps. Electron's CPU and memory include its process tree. A simultaneous tree-wide lifetime peak is unavailable.

The figures below are medians across launches. CPU includes the whole process during the timed interval, divided by its own view count. Idle has no scheduled updates. Peak is lifetime physical footprint at the end of the interval. Each cell shows **Kui / GPUI**.

| Scene | CPU ms/update | Ending MiB | Peak MiB | RSS MiB | Callback p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Idle | — | 36.985 / 38.485 | 145.250 / 146.755 | 92.845 / 92.405 | — |
| Changing text | 1.349 / 2.086 | 151.375 / 152.660 | 151.375 / 152.660 | 93.365 / 92.780 | 9.015 / 8.378 |
| Unchanged text | 1.250 / 1.412 | 150.955 / 152.625 | 150.955 / 152.625 | 92.975 / 92.710 | 8.904 / 8.380 |
| Service health | 1.454 / 2.299 | 152.780 / 154.500 | 152.780 / 154.500 | 94.830 / 95.200 | 8.936 / 8.424 |
| Build queue | 1.356 / 1.798 | 152.780 / 153.660 | 152.780 / 153.700 | 94.770 / 94.410 | 8.993 / 8.412 |
| Languages | 1.527 / 2.664 | 153.160 / 159.060 | 153.160 / 159.080 | 98.310 / 103.550 | 8.982 / 8.419 |
| Grid | 2.895 / 6.473 | 159.780 / 199.560 | 159.780 / 199.610 | 97.720 / 140.660 | 9.020 / 8.401 |

Kui retired fewer instructions in every active pair. GPUI had lower idle CPU at the median (0.086% of one core versus 0.092%), and lower RSS in 20 of 30 pairs. The [callback counts](../tools/ui-comparison/quiet-run/steady/suite-cadence.csv) include two Kui gaps above 12.5 ms and zero for GPUI. The [Metal trace](#what-reached-the-display) observes a different event.

### Three-second checks

In the [text](../tools/ui-comparison/quiet-run/steady/text.csv) and [dashboard and grid](../tools/ui-comparison/quiet-run/steady/load.csv) rechecks, Kui used less CPU than GPUI in 23 of 24 pairs and less than previous Kui in 14. Compared with previous Kui, unchanged text improved by 1.1% at the median and changing text cost 2.2% more. Both maintained about 120 updates/s. Against GPUI, the respective CPU savings were 4.7% and 34.2%.

| CPU ms/update | Previous Kui | Kui | GPUI | Kui wins vs previous | Kui wins vs GPUI |
| --- | ---: | ---: | ---: | ---: | ---: |
| Changing text | 1.498 | 1.531 | 2.325 | 2/6 | 6/6 |
| Unchanged text | 1.339 | 1.324 | 1.390 | 4/6 | 5/6 |
| Service health | 1.559 | 1.568 | 2.399 | 3/6 | 6/6 |
| Grid | 3.131 | 3.121 | 6.446 | 5/6 | 6/6 |

The [stricter audit](../tools/ui-comparison/quiet-run/steady/audit.csv) accepted 237 windows including 12 warmups and rejected eight attempts. Median estimated background CPU was 8.96% and the maximum was 14.11%. No compiler was detected during any attempt. This batch ran from 20:02 to 20:17 local time, after the first pass and the paired check.

## First pass during quiet intervals

In the [first 153 launches](../tools/ui-comparison/quiet-run/suite.csv) Kui had a lower ending footprint than GPUI in all 30 pairs, a lower peak in 29 and lower RSS in 10. It used less CPU in 19 of 24 active pairs and fewer instructions in all 24. GPUI had the shorter callback p95 in 23 of 24. The first view medians were 119.34 ms for previous Kui, 121.78 ms for Kui and 122.34 ms for GPUI.

Changing text was faster than GPUI in every pair in both the desktop suite and the [longer text runs](../tools/ui-comparison/quiet-run/text.csv). Unchanged text changed rank with the sample window. Kui won two of six short pairs against GPUI and five of six longer pairs. Against the previous build it won three of six in each. Comparing headless glyph timing alone would miss this variability.

| Three-second window | Previous Kui ms/update | Kui ms/update | GPUI ms/update | Kui CPU wins vs previous | Kui CPU wins vs GPUI |
| --- | ---: | ---: | ---: | ---: | ---: |
| Changing text | 0.427 | 0.469 | 0.767 | 1/6 | 6/6 |
| Unchanged text | 0.374 | 0.376 | 0.414 | 3/6 | 5/6 |
| Service health | 1.462 | 1.533 | 2.354 | 1/6 | 6/6 |
| Grid | 2.850 | 3.016 | 6.696 | 2/6 | 6/6 |

Across these longer runs, Kui beat GPUI in 23 of 24 CPU pairs and lost 17 of 24 to previous Kui. Median instructions per update changed by less than 0.4% in all four scenes. CPU time varied much more, including between the short and long [dashboard and grid runs](../tools/ui-comparison/quiet-run/load.csv). The desktop dashboard in particular had just three launches per app. These measurements do not establish a uniform update speedup.

In [ten alternating headless trials](../tools/ui-comparison/quiet-run/labels.csv), the median of per-launch medians shifted from 10.30 to 10.20 µs for static text, 43.85 to 43.25 µs for new labels, 73.00 to 73.45 µs on revisits and 70.80 to 70.80 µs for mixed scripts. All four fingerprints matched. All [20 checkpoints](../tools/ui-comparison/quiet-run/verify.csv) through frame 1,440 in five scenes matched the previous build. The 1,280 × 1,120 content areas of idle and unchanged-text windows were pixel-identical between Kui builds.

## Consecutive launches under a tighter limit

The [paired recheck](../tools/ui-comparison/quiet-run/paired.csv) removed GPUI from the rotation to minimize time between the two Kui builds. Each trial ran both builds for three seconds each per scene, reversing order on the next trial. We repeated the entire pair if either window exceeded 15% mean background CPU or a compiler was detected. The [audit](../tools/ui-comparison/quiet-run/paired-audit.csv) contains 36 accepted pairs plus a warmup and one rejection. Median background CPU across measured windows was 8.79%.

| Scene | Previous ms/update | Kui ms/update | Median change within pairs | Lower CPU in |
| --- | ---: | ---: | ---: | ---: |
| Changing text | 1.424 | 1.388 | −1.32% | 5/6 |
| Unchanged text | 1.252 | 1.261 | +1.46% | 3/6 |
| Service health | 1.477 | 1.507 | +0.94% | 2/6 |
| Grid | 2.935 | 2.944 | −0.24% | 3/6 |
| Queue | 1.431 | 1.405 | −0.60% | 4/6 |
| Languages | 1.561 | 1.592 | +2.40% | 3/6 |

Across all 36 pairs the median of the individual percentage changes was −0.42%. Kui used less CPU in 20, less RSS in 35 and had a shorter callback p95 in 20. The paired percentage uses each trial's baseline, so it can differ from the ratio of the two columns of medians. Absolute CPU time rose sharply for **both** builds as the machine became quieter, while retired instructions stayed similar. The counters do not establish the cause. Compare the builds within the same batch. Small regressions remain possible, especially for the dashboard and unchanged text.

## What reached the display

Separate [instrumented launches](../tools/ui-comparison/quiet-run/presentation.csv) observe Metal's `presentedTime` on the direct paths. The observer logs just before presentation and adds its own overhead. Submission-to-presentation delay includes queueing and the compositor. It cannot tell when a key press reaches the screen. Intervals are pooled within builds and scenes without bridging launches.

| Workload and build | Submit p95 ms | Presentation p95 ms | Gaps over 12.5 ms | Median delay ms |
| --- | ---: | ---: | ---: | ---: |
| Changing, previous | 9.020 | 8.334 | 0/1,077 | 31.67 |
| Changing, Kui | 8.914 | 8.334 | 0/1,077 | 31.64 |
| Changing, GPUI | 9.113 | 8.334 | 1/1,076 | 31.05 |
| Unchanged, previous | 8.922 | 8.334 | 1/1,076 | 31.82 |
| Unchanged, Kui | 8.976 | 8.334 | 0/1,077 | 31.84 |
| Unchanged, GPUI | 8.633 | 8.337 | 1/1,075 | 31.88 |

The [pooled trace](../tools/ui-comparison/quiet-run/pooled.csv) contains no zero timestamps. The [three long intervals](../tools/ui-comparison/quiet-run/gaps.csv) are too few to establish a reliable advantage. In each case the current submission interval was 8.38–9.08 ms. The 15.54–16.25 ms submission gap came two frames later, consistent with backpressure after the missed refresh. All three builds usually presented once per refresh, about 32 ms after submission.

The [separate GPU completion experiment](../tools/ui-comparison/backpressure/README.md) found two distinct delays on the previous Kui build. In one case GPU work ended 0.553 ms after submission, the frame appeared 40.247 ms after submission and drawable acquisition stalled two submissions later. In another case a drawable was available 14.515 ms before submission. The first is consistent with downstream backpressure. The second leaves scheduling and driver work open. Neither identifies a slow shader as the cause.

The experimental CAMetalDisplayLink path improved submission regularity but added roughly 9 ms of presentation delay and raised memory use in the pilot. Disabling display sync also produced irregular intervals. Both experiments stayed out of the runtime. These exploratory traces ran separately and some overlapped compilation.

## Which allocations changed

* The private macOS runner issues only direct draws, including its wgpu fallback. On Metal-only builds outside validation runs it now skips creating the indirect-command validation pipelines. A [same-binary pilot](../tools/ui-comparison/rss/README.md) attributed about 78% of the change in touched executable pages to Naga code. Public constructors keep wgpu defaults. Set `WGPU_VALIDATION_INDIRECT_CALL=1` to restore eager setup. Introducing indirect commands or sharing this runner's device with apps would require restoring the ordinary constructor.
* The native font catalog shares the deferred file source across faces. The path index exists only during a scan. Refresh still checks revision and face indices, and the lookup retains the source for as long as its identity is used. In [ten isolated pairs](../tools/ui-comparison/stacks/catalog.md) this removed 1,335 live Rust allocations per session, including 1,254 of at most 64 bytes. Requested live bytes fell from 673,502 to 586,696. Both builds listed 689 families and reported zero changed faces on an unchanged reload.
* Encoder and pass labels use a fixed 64-byte stack buffer for the two numeric IDs, avoiding a temporary Rust string. Metal can still allocate its own label. This change does not remove text shaping or skip unchanged frames.

## Why idle RSS is still higher

In [four rotations](../tools/ui-comparison/quiet-run/rss.csv), the same Kui executable with indirect validation enabled used 1,184 KiB more RSS. Its resident executable segment grew by 1,216 KiB. The difference is largely code and metadata touched at startup. The final build still had 568 KiB more RSS than GPUI in this diagnostic and 0.63 MiB more on the first pass and 0.44 MiB more on the quieter pass.

| Three-second idle median, KiB | RSS | Resident executable | Default zone live | Default zone fragmentation |
| --- | ---: | ---: | ---: | ---: |
| Previous Kui | 96,112 | 6,944 | 8,516 | 4,714.5 |
| Kui | 95,080 | 5,872 | 8,323.5 | 4,942 |
| Kui with eager setup | 96,264 | 7,088 | 8,463.5 | 4,790.5 |
| GPUI | 94,512 | 2,752 | 9,677 | 2,355.5 |

Kui has 3,120 KiB more resident executable pages and 2,586.5 KiB more fragmented default-zone memory than GPUI. It also holds fewer live bytes and less dirty graphics memory. These categories have different accounting and cannot be summed to predict RSS. Fragmentation includes unused portions of pages that still contain live objects. Freeing a small allocation does not guarantee that macOS can reclaim a page.

### Live heap after twelve seconds

These are single process snapshots with system frameworks included. Each cell gives **previous Kui / Kui / GPUI**. The three idle windows had no further view callbacks between 2.1 s and 12 s. The service dashboard ended just 0.093 MiB below GPUI in physical footprint, a much smaller margin than in the short suite.

| Window | Live blocks | Blocks ≤64 bytes | Total live bytes |
| --- | ---: | ---: | ---: |
| [Idle](../tools/ui-comparison/quiet-run/idle-heap.csv) | 65,682 / 64,025 / 51,795 | 50,447 / 48,972 / 39,164 | 9,024,435 / 8,799,043 / 10,709,897 |
| [Changing text](../tools/ui-comparison/quiet-run/text-heap.csv) | 66,584 / 64,989 / 51,982 | 50,563 / 49,114 / 39,278 | 9,569,987 / 9,380,275 / 10,765,113 |
| [Dashboard](../tools/ui-comparison/quiet-run/monitor-heap.csv) | 70,122 / 68,222 / 53,701 | 51,060 / 49,544 / 39,922 | 11,776,739 / 11,459,363 / 12,383,097 |

[Allocation stack logging](../tools/ui-comparison/quiet-run/attribution.csv) is a separate three-second diagnostic with different counting rules. It assigns records to the first matching symbol walking up from allocation. In idle Kui, the largest named groups were NSWindow initialization (5,611), font scanning (4,271) and AppKit main menu installation (3,506). Another 21,336 of 34,954 records fell outside the named groups. The main menu count is a useful lead for the next comparison because GPUI had just one record there. Removing normal macOS menus for a benchmark would change the app.

The prior `FaceInfo::clone` group fell from 5,198 to zero, but the surrounding scan rose from 122 to 4,271. Family and PostScript name copies remain. The indirect validation group went from 2,467 to zero, while other stacks grew. The net change in the logged idle total was 1,184 fewer records. The [font census](../tools/ui-comparison/stacks/catalog.csv) and uninstrumented heap tables are better measures of actual savings.

## Measurement conditions

The [runner](../tools/ui-comparison/quiet-suite.sh) used the same 640 × 560 windows at 2× scale, checked GPUI glyph rasterization and captured each window after timing in the third rotation. It measured 1.5 s after a 600 ms warmup, with three rotations for all six executables and three reversed rotations for both Kui builds and GPUI on idle and both text scenes. The three-second rechecks used all six launch orders. Medians give every launch equal weight. A matched pair shares a scene and rotation. It cannot eliminate scheduling or clock speed differences.

The Mac was shared and intermittently busy during the first pass. Its [load audit](../tools/ui-comparison/quiet-run/audit.csv) shows 338 accepted attempts including warmups and diagnostics, 156 rejected attempts and about 135 minutes of waiting. No accepted attempt had a sampled compiler match. Before launch the median host load was 14.50% and the maximum was 19.97%. During the 237 desktop windows including warmups, the estimated background CPU median was 14.23% and the maximum was 19.95%. Diagnostics used a separate 30% total CPU limit including their own work. This is a comparison in quiet intervals on a shared machine. Half-second sampling can miss short jobs, and the guard does not control GPU contention, CPU frequencies or memory pressure.

Separate [wake measurements](../tools/ui-comparison/quiet-run/wake.csv) covered 400 events. The median of four per-launch worker-to-view medians went from 141.5 to 143.25 µs and event-to-view from 76.25 to 77.5 µs. Instrumented work per frame went from 400 to 380 µs on [changing text](../tools/ui-comparison/quiet-run/text-phases.csv), 217 to 238 µs on [unchanged text](../tools/ui-comparison/quiet-run/repeat-phases.csv) and 459 to 439 µs on the [dashboard](../tools/ui-comparison/quiet-run/monitor-phases.csv). These phases exclude parts of process CPU and have their own instrumentation overhead.
