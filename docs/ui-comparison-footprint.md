# Kui, GPUI and the cost of waiting for a drawable

18 December 2026 · Apple M3 Pro, 36 GB · macOS 27.2.1 · 120 Hz · arm64 Rust 1.100.1

[Full comparison](../tools/ui-comparison/default-run/suite.csv) · [Raw launches](../tools/ui-comparison/default-run/suite.jsonl) · [Reproduce](../tools/ui-comparison/README.md#memory-and-callback-timing) · [Previous build](ui-comparison-quiet.md)

The [post-cleanup rerun](ui-comparison-cleanup.md) compares the final default below against the build with the [stability fixes](../tools/ui-comparison/README.md#stability-run-on-18-december-2026).

**GPUI still leads on idle RSS and callback p95.** The final default cut median idle RSS by 0.105 MiB against previous Kui. GPUI retained a 0.175 MiB advantage. Kui used 1.615 MiB less idle physical memory than GPUI and peaked 1.635 MiB lower. The primary suite favored Kui over GPUI in 23 of 24 comparisons for CPU per update and all 24 for retired instructions. GPUI won all 24 for callback p95.

**Earlier callbacks cost CPU.** Starting the view while acquiring the drawable improved callback p95 in all 36 matched comparisons, but CPU per update rose by a median 2.62%. Turning overlap on and off in the same executable confirmed the cost on text. To avoid that extra CPU cost by default, the new scheduling path requires `KUI_OVERLAP_FRAME=1` on macOS. Both modes include the font, menu and renderer changes.

**A smaller CPU regression remains possible.** The final build used a median 1.12% more CPU per update than previous Kui in consecutive pairs. Changing text improved 0.99%, while unchanged text cost 1.70% more. Both held roughly 120 updates/s.

## Final default

The [desktop results](../tools/ui-comparison/default-run/suite.csv) compare **previous Kui / final Kui / GPUI** in the same quiet run. The text and idle rows have six launches per build and the other rows have three. CPU measures process time per view callback. Callback p95 measures the interval between views, including the time between frames.

| Scene | Callback p95 ms | CPU ms/update | RSS MiB | Physical footprint MiB |
| --- | ---: | ---: | ---: | ---: |
| Idle | — | — | 92.630 / 92.525 / 92.350 | 36.835 / 36.845 / 38.460 |
| Changing text | 9.034 / 9.050 / 8.405 | 1.516 / 1.596 / 2.327 | 93.245 / 93.210 / 92.830 | 151.300 / 151.320 / 152.640 |
| Unchanged text | 9.080 / 9.100 / 8.425 | 1.303 / 1.297 / 1.423 | 92.765 / 92.760 / 92.725 | 150.805 / 150.915 / 152.570 |
| Service health | 9.139 / 9.111 / 8.478 | 1.550 / 1.545 / 2.369 | 94.780 / 94.880 / 95.440 | 152.800 / 152.970 / 154.690 |
| Build queue | 9.071 / 9.062 / 8.440 | 1.452 / 1.431 / 1.947 | 94.810 / 94.800 / 94.450 | 152.830 / 152.940 / 153.670 |
| Languages | 9.007 / 9.089 / 8.441 | 1.650 / 1.563 / 2.717 | 97.980 / 98.300 / 103.500 | 152.910 / 153.310 / 158.990 |
| Grid | 9.018 / 9.229 / 8.359 | 3.089 / 3.042 / 6.353 | 97.640 / 97.450 / 140.610 | 159.720 / 159.700 / 199.520 |

Across all scenes, Kui used less peak and ending physical memory than GPUI in 28 of 30 comparisons, and less RSS in 11. Idle peak physical memory was 145.100 / 145.105 / 146.740 MiB. Compared with previous Kui, the final build won 12 of 24 active CPU pairs with a median change of +0.28%. Changing text was more expensive in five of six short trials.

### Five frameworks with default settings

| Build | First view ms | Idle RSS MiB | Idle physical MiB | New text CPU ms/update | Unchanged CPU ms/update | Grid CPU ms/update |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kui | 142.59 | 92.525 | 36.845 | 1.596 | 1.297 | 3.042 |
| GPUI | 142.71 | 92.350 | 38.460 | 2.327 | 1.423 | 6.353 |
| iced | 135.71 | 94.340 | 37.750 | 3.368 | 1.906 | 3.782 |
| egui | 171.74 | 112.230 | 58.140 | 2.934 | 2.301 | 4.015 |
| Electron | 317.39 | 366.830 | 89.970 | 6.598 | 1.226 | 15.370 |

First view is the median across 21 launches per build from the first three rotations. Previous Kui measured 143.27 ms. Kui and GPUI were within 0.12 ms. Electron spent the least CPU on unchanged text and ran the grid at 102.6 updates/s versus about 120 for the Rust apps.

### Three-second checks

The [text](../tools/ui-comparison/default-run/text.csv) and [load](../tools/ui-comparison/default-run/load.csv) runs used six orders per scene. Kui beat GPUI on CPU in all 24 comparisons. GPUI had lower callback p95 in 23. The table keeps the same **previous Kui / final Kui / GPUI** order.

| Scene | CPU ms/update | Callback p95 ms | Final Kui CPU wins vs previous |
| --- | ---: | ---: | ---: |
| Changing text | 1.556 / 1.540 / 2.323 | 9.014 / 8.988 / 8.564 | 3/6 |
| Unchanged text | 1.339 / 1.329 / 1.484 | 9.020 / 9.032 / 8.497 | 4/6 |
| Service health | 1.556 / 1.574 / 2.417 | 9.036 / 9.027 / 8.534 | 1/6 |
| Grid | 3.133 / 3.140 / 6.349 | 9.025 / 9.045 / 8.362 | 2/6 |

The short changing-text slowdown did not persist over three seconds. The dashboard and grid were slightly more expensive in these runs. Both Kui builds and GPUI sustained 119.64–119.99 updates/s across the four scene medians.

### Final consecutive pairs

The [36 matched pairs](../tools/ui-comparison/default-run/paired.jsonl) used alternating launch order and three seconds per window. CPU per update fell in 12 pairs. The [audit](../tools/ui-comparison/default-run/paired-audit.csv) recorded one retry, with background CPU at most 13.27% for accepted pairs. Changes are medians of the individual pair changes. The [summary](../tools/ui-comparison/default-run/paired.csv) also provides medians by build.

| Scene | CPU/update | Instructions/update | Callback p95 | Pairs with lower CPU |
| --- | ---: | ---: | ---: | ---: |
| Changing text | −0.99% | +0.20% | −0.37% | 3/6 |
| Unchanged text | +1.70% | +0.06% | +0.04% | 2/6 |
| Service health | +1.18% | +0.15% | +0.33% | 2/6 |
| Build queue | +3.29% | +0.18% | +0.29% | 0/6 |
| Languages | +0.57% | −0.03% | −0.69% | 2/6 |
| Grid | +0.12% | −0.04% | +0.07% | 3/6 |
| All | +1.12% | +0.06% | +0.07% | 12/36 |

The build queue had the most consistent increase in this batch. Its short desktop runs had favored the new build in two of three trials. This is the clearest remaining workload to profile before claiming CPU parity.

### Display and wake timing

The [Metal observer](../tools/ui-comparison/default-run/pooled.csv) recorded no zero timestamps. Presentation p95 was 8.334 ms on both Kui builds for changing and unchanged text. GPUI measured 8.334 and 8.336 ms. Across both scenes there were [seven gaps over 12.5 ms](../tools/ui-comparison/default-run/gaps.csv) in 2,147 presentation intervals for final Kui, four in 2,150 for previous Kui and five in 2,149 for GPUI. The [uninstrumented desktop run](../tools/ui-comparison/default-run/suite-cadence.csv) separately recorded five callback gaps over 12.5 ms on final Kui and none on either reference. The small counts and differences between batches make it hard to rank rare stalls.

All [400 wakes](../tools/ui-comparison/default-run/wake.csv) arrived. Median worker-to-view time was 146.50 µs before and 148.25 µs after. Median measured work in the runner changed from 437.3 to 418.9 µs on [changing text](../tools/ui-comparison/default-run/text-phases.csv), 240.0 to 235.9 µs on [unchanged text](../tools/ui-comparison/default-run/repeat-phases.csv) and 457.2 to 456.2 µs on the [dashboard](../tools/ui-comparison/default-run/monitor-phases.csv). These exclude drawable wait and CPU outside the measured phases.

### Memory diagnostics

Four [idle rotations](../tools/ui-comparison/default-run/rss.csv) placed Kui 288 KiB above GPUI in RSS. The default allocator zone held 1,358.5 KiB less live data in Kui, but had 2,599.5 KiB more fragmentation. Kui had 2,960 KiB more of its executable resident. Compared with previous Kui, resident executable size fell 160 KiB and fragmentation rose 129.5 KiB. The median RSS saving in this probe was 48 KiB. The separate [12-second sample](../tools/ui-comparison/default-run/idle-memory.csv) put Kui at 92.516 MiB and GPUI at 92.391 MiB. All three measurements point to a small RSS deficit at idle.

[Idle heap counts](../tools/ui-comparison/default-run/idle-heap.csv) fell from 64,074 to 64,027 in Kui, including 47 fewer blocks up to 64 bytes. GPUI had 51,696 live allocations, yet held 1.82 MiB more live heap bytes. In the [stack sample](../tools/ui-comparison/default-run/attribution.csv), the font scan accounted for 4,271 small allocations and AppKit main menu installation for 3,507. The [menu fix](#appkit-menus) helps apps that replace menus, while the benchmark installs one standard menu.

The [dashboard](../tools/ui-comparison/default-run/monitor-memory.csv) grew from 94.734 to 96.406 MiB RSS between 2.1 and 12 seconds, crossing GPUI's 95.312 to 95.484 MiB. At 12 seconds Kui still had slightly lower physical footprint, 154.501 versus 154.688 MiB. [Changing text](../tools/ui-comparison/default-run/text-memory.csv) ended at 92.938 MiB RSS in both apps.

### Validation

The [audit](../tools/ui-comparison/default-run/audit.csv) accepted 338 windows after six retries. All started at or below 15% host CPU, with no compilers detected. Background CPU for 237 desktop windows including warmups had a median of 8.89% and a maximum of 14.49%. Diagnostics shared the first pass's 30% limit on total CPU. All [20 checkpoints](../tools/ui-comparison/default-run/verify.csv) and [four text fingerprints](../tools/ui-comparison/default-run/labels.csv) matched. Headless unchanged text measured 10.95 µs before and 11.05 µs after. New labels took 44.10 and 43.55 µs.

Both passes produced 42 nonblank window captures each. The idle and unchanged-text content regions matched previous Kui pixel for pixel in both passes. The release test selection passed 804 tests with one personal-dictionary test ignored. Six load-guard tests, the native menu check, Metal validation and strict Clippy passed. The results apply to this machine and display setting.

## Frame overlap experiment

The rest of the report describes the **first pass, with overlap enabled**, including the allocation and timing diagnostics. The only production code change between passes was the default for `KUI_OVERLAP_FRAME`. Each pass has its own previous Kui and GPUI measurements.

[Overlap data](../tools/ui-comparison/footprint-run/suite.jsonl)

### Desktop results

The overlap [desktop suite](../tools/ui-comparison/footprint-run/suite.csv) has 153 launches. Each cell gives **previous Kui / new Kui / GPUI**. The two text scenes and idle have six launches per build and the remaining scenes have three. The interval column measures time between end-of-view markers, after constructing the scene and before presentation.

| Scene | Callback p95 ms | CPU ms/update | RSS MiB | Physical footprint MiB |
| --- | ---: | ---: | ---: | ---: |
| Idle | — | — | 92.685 / 92.565 / 92.335 | 36.885 / 36.840 / 38.430 |
| Changing text | 9.054 / 8.474 / 8.388 | 1.477 / 1.526 / 2.210 | 93.195 / 93.110 / 92.815 | 151.195 / 151.225 / 152.665 |
| Unchanged text | 9.148 / 8.410 / 8.412 | 1.247 / 1.315 / 1.383 | 92.805 / 92.645 / 92.765 | 150.850 / 150.750 / 152.600 |
| Service health | 9.137 / 8.512 / 8.481 | 1.419 / 1.510 / 2.358 | 94.690 / 94.610 / 95.280 | 152.720 / 152.700 / 154.590 |
| Build queue | 9.066 / 8.438 / 8.411 | 1.483 / 1.522 / 1.832 | 94.730 / 94.590 / 94.440 | 152.750 / 152.740 / 153.750 |
| Languages | 9.078 / 8.570 / 8.430 | 1.604 / 1.590 / 2.601 | 98.380 / 98.360 / 103.520 | 153.240 / 153.360 / 158.990 |
| Grid | 9.286 / 9.024 / 8.361 | 3.146 / 2.836 / 6.401 | 97.660 / 97.410 / 140.620 | 159.700 / 159.410 / 199.640 |

The 0.002 ms difference on unchanged text amounts to two microseconds. Kui won only one of six such pairs against GPUI in this batch. Across all 24 active pairs, Kui beat GPUI four times on callback p95, 22 times on CPU and 24 times on instructions. The [pooled interval counts](../tools/ui-comparison/footprint-run/suite-cadence.csv) contain two callback gaps over 12.5 ms for Kui, four for previous Kui and zero for GPUI.

Kui used less RSS than previous Kui in 23 of 30 comparisons and less than GPUI in 13. Peak and ending physical footprint were lower than GPUI in all 30. Median idle lifetime peak fell from 145.165 to 145.100 MiB. GPUI peaked at 146.705 MiB. These are snapshots of the same session, so use the previous build in this run as the baseline. The font inventory and machine load differed from the earlier study.

### Across the five frameworks

| Build | First view ms | Idle RSS MiB | Idle physical MiB | New text CPU ms/update | Unchanged CPU ms/update | Grid CPU ms/update |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kui | 140.87 | 92.565 | 36.84 | 1.526 | 1.315 | 2.836 |
| GPUI | 149.28 | 92.335 | 38.43 | 2.210 | 1.383 | 6.401 |
| iced | 151.57 | 94.33 | 37.74 | 3.571 | 1.695 | 3.670 |
| egui | 169.71 | 111.89 | 57.81 | 2.623 | 2.273 | 4.001 |
| Electron | 316.21 | 366.64 | 90.52 | 6.478 | 1.242 | 15.343 |

The first-view column uses the first three rotations across all scenes, 21 launches per build. Previous Kui measured 142.74 ms. Electron led on unchanged-text CPU. Its grid ran at about 103 updates/s against roughly 120 for the Rust apps.

### Longer update checks

The [text](../tools/ui-comparison/footprint-run/text.csv) and [load](../tools/ui-comparison/footprint-run/load.csv) runs sampled three seconds in each of six launch orders. Entries again show **previous Kui / new Kui / GPUI**.

| Scene | Callback p95 ms | CPU ms/update | New Kui CPU wins vs previous | New Kui p95 wins vs GPUI |
| --- | ---: | ---: | ---: | ---: |
| Changing text | 9.016 / 8.476 / 8.403 | 1.536 / 1.519 / 2.356 | 4/6 | 2/6 |
| Unchanged text | 9.024 / 8.403 / 8.611 | 1.319 / 1.375 / 1.478 | 2/6 | 5/6 |
| Service health | 8.970 / 8.516 / 8.452 | 1.528 / 1.574 / 2.351 | 2/6 | 1/6 |
| Grid | 9.039 / 8.927 / 8.357 | 3.121 / 3.018 / 6.348 | 5/6 | 0/6 |

Versus previous Kui, all 24 longer comparisons had lower callback p95. Median CPU per update increased by 4.2% on unchanged text and 3.0% on the dashboard. It decreased by 1.1% on changing text and 3.3% on the grid. Against GPUI, CPU favored Kui in 23 of 24 longer comparisons. Both sustained roughly 120 updates/s.

### Consecutive update comparisons

The [matched launches](../tools/ui-comparison/footprint-run/paired.jsonl) ran previous and new Kui consecutively for three seconds each, reversing their order on every rotation. The [load check](../tools/ui-comparison/footprint-run/paired-audit.csv) retried one pair and accepted 36 plus the warmup. The maximum background load of an accepted window was 13.16%. Each change below is the median of the individual pairwise changes. Dividing the [group medians](../tools/ui-comparison/footprint-run/paired.csv) can give different results.

| Scene | CPU/update | Instructions/update | Callback p95 | Pairs with lower CPU |
| --- | ---: | ---: | ---: | ---: |
| Changing text | +0.79% | −1.23% | −5.79% | 3/6 |
| Unchanged text | +2.35% | +0.12% | −7.04% | 1/6 |
| Service health | +4.58% | −1.60% | −5.64% | 2/6 |
| Build queue | −0.91% | −1.61% | −6.14% | 4/6 |
| Languages | +4.34% | −1.53% | −5.11% | 0/6 |
| Grid | −3.96% | −1.08% | −0.82% | 4/6 |
| All | +2.62% | −1.23% | −5.70% | 14/36 |

All 36 pairs had lower callback p95. Both builds sustained 119.89–119.99 updates/s across the six scene medians. CPU per update increased by a median 34 µs despite fewer instructions in 32 pairs. Median user CPU rose 25.5 µs and kernel CPU fell 4.5 µs. Each median is independent. The data rule out a uniform reduction in update cost.

### Same executable with overlap on and off

To isolate the pacing policy, the [final experiment of the first pass](../tools/ui-comparison/footprint-run/overlap.jsonl) alternated which setting launched first, ten pairs per text scene, three seconds per launch. The [audit](../tools/ui-comparison/footprint-run/overlap-audit.csv) retried a warmup and accepted every measured pair. The maximum background load for accepted pairs was 12.74%. The first two columns below show [group medians](../tools/ui-comparison/footprint-run/overlap.csv). The last two take the median change within pairs.

| Scene | Callback p95 ms off / on | CPU ms/update off / on | Paired change in p95 | Paired change in CPU |
| --- | ---: | ---: | ---: | ---: |
| Changing text | 9.014 / 8.482 | 1.500 / 1.548 | −5.93% | +4.07% |
| Unchanged text | 9.006 / 8.402 | 1.327 / 1.333 | −6.69% | +3.29% |

Across the 20 pairs, overlap lowered p95 every time, by a median 6.30%. CPU per update rose in 16 pairs, by a median 3.30% across all 20. [Callback gaps over 12.5 ms](../tools/ui-comparison/footprint-run/overlap-cadence.csv) totaled nine with overlap off and eleven with it on. This isolated cost, together with the matched update comparison, is why overlap remains opt-in.

### What Metal reported

The [instrumented trace](../tools/ui-comparison/footprint-run/pooled.csv) pools drawable timestamps within each launch without bridging launches. Metal reported positive timestamps on every callback. These probes add observers and run separately from CPU and memory sampling.

| Scene and build | Submission p95 ms | Presentation p95 ms | Gaps over 12.5 ms | Median submit to presentation ms |
| --- | ---: | ---: | ---: | ---: |
| Changing, previous | 9.056 | 8.334 | 1/1,076 | 31.620 |
| Changing, Kui | 8.928 | 8.334 | 0/1,077 | 31.962 |
| Changing, GPUI | 9.073 | 8.336 | 2/1,075 | 31.325 |
| Unchanged, previous | 9.018 | 8.334 | 3/1,074 | 31.855 |
| Unchanged, Kui | 9.060 | 8.334 | 1/1,076 | 31.980 |
| Unchanged, GPUI | 8.889 | 8.334 | 3/1,074 | 31.994 |

The earlier view callback mostly changed the time available for preparing the frame. Median submission-to-presentation delay increased by 0.342 ms on changing text and 0.125 ms on unchanged text against previous Kui. Presentation p95 was essentially identical across builds. One [late presentation](../tools/ui-comparison/footprint-run/gaps.csv) for Kui versus five for GPUI is too few events to establish a lasting advantage.


## Where the time went

The [earlier frame trace](../tools/ui-comparison/backpressure/repeat.csv) put the median drawable arrival 0.527 ms after the display tick. Kui used to wait for both before calling the app's view. Any variation in the wait could reach the callback, even for an unchanged view. With `KUI_OVERLAP_FRAME=1`, the Mac runner builds a continuing animation's view on the display tick while the worker finishes acquiring the drawable.

If the view finishes first, the display list stays in the core. The runner stores the viewport and timing, returns to AppKit and submits on the worker's wake. App effects and capture requests run once with the view. Input, a replacement redraw, a resize, a surface reset or a timeout can invalidate the pending list. Idle windows and hosts without a display link keep their previous behavior. The default waits for the drawable.

The [pacing validation](../tools/ui-comparison/overlap/README.md) ran four 270-frame smoke checks with normal settings, Metal submission disabled, overlap disabled and the acquisition worker disabled. With an artificial 12 ms delay, the runner handled 25 invalidations and acknowledged all 50 wakes. This test exercises superseded work that an ordinary steady animation may never encounter.

In the [wake probe](../tools/ui-comparison/footprint-run/wake.csv), the median worker-to-view time changed from 145.50 to 145.25 µs, with all 400 wakes acknowledged. The frame statistics below use four launches of 120 samples per scene and build. Work sums the measured phases of a frame, excluding acquisition wait. Median work and individual phase medians need not add up. All values are in µs, **previous / new Kui**.

| Scene | Median view | Median layout | Median render | Median work | Work p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Changing text](../tools/ui-comparison/footprint-run/text-phases.csv) | 187.4 / 197.4 | 104.7 / 110.0 | 125.5 / 118.9 | 424.9 / 435.5 | 581.8 / 627.5 |
| [Unchanged text](../tools/ui-comparison/footprint-run/repeat-phases.csv) | 57.9 / 60.4 | 61.6 / 63.4 | 127.7 / 123.8 | 250.2 / 254.5 | 389.2 / 427.9 |
| [Service health](../tools/ui-comparison/footprint-run/monitor-phases.csv) | 197.2 / 212.8 | 130.9 / 146.4 | 125.0 / 126.8 | 461.0 / 496.8 | 692.1 / 744.5 |

Callbacks became more regular even though work p95 increased on all three workloads. The dashboard spent most of the additional median time in the view and layout. Phase times measure elapsed time inside the runner. Process CPU also includes the worker and kernel time.

## Where the memory went

The [idle trace](../tools/ui-comparison/footprint-run/idle-memory.csv) recorded three Kui views and two GPUI views, all by 0.2 seconds. No more views occurred through 12 seconds. At 2.1 seconds Kui's RSS was 92.469 MiB against 92.391 MiB for GPUI. At 12 seconds the order flipped to 92.297 versus 92.344 MiB. This single trajectory illustrates the sensitivity of a small gap to sampling time. The six-launch median is more useful for comparing the builds.

All three builds released 104 MiB of transient graphics memory between 0.2 and 2.1 seconds. Kui's idle IOAccelerator charge fell from 1.406 to 1.281 MiB relative to the previous build. GPUI used 4.203 MiB. IOSurface stayed at 11.188 MiB for all three.

These [heap](../tools/ui-comparison/footprint-run/idle-heap.csv) snapshots are from the end of each 12-second run. Each cell shows **previous Kui / new Kui / GPUI**.

| Scene | Live allocations | Of which ≤64 bytes | Live bytes |
| --- | ---: | ---: | ---: |
| Idle | 64,078 / 64,037 / 51,764 | 49,031 / 48,984 / 39,149 | 8,786,083 / 8,793,827 / 10,710,937 |
| [Changing text](../tools/ui-comparison/footprint-run/text-heap.csv) | 65,002 / 64,972 / 51,982 | 49,159 / 49,123 / 39,278 | 9,342,899 / 9,347,443 / 10,764,489 |
| [Service health](../tools/ui-comparison/footprint-run/monitor-heap.csv) | 68,492 / 68,234 / 53,691 | 49,652 / 49,572 / 39,922 | 11,535,763 / 11,446,035 / 12,374,601 |

The [dashboard trace](../tools/ui-comparison/footprint-run/monitor-memory.csv) also shows a longer-lived cost. From 2.1 to 12 seconds, Kui's RSS grew from 94.672 to 96.250 MiB. GPUI rose from 95.156 to 95.312 MiB. Kui still used less physical memory at 12 seconds, 154.360 versus 154.532 MiB. The short desktop run misses the change in RSS ordering.

### Font catalog and fragmentation

Four [rotations at three seconds](../tools/ui-comparison/footprint-run/rss.csv) used `ps`, `vmmap` and `footprint` on the same idle process. The last row forces wgpu to compile its indirect validation pipelines on the new build as a control. Columns are medians in KiB. They measure different aspects of residency and cannot be added to obtain RSS.

| Build | RSS | Resident executable | Default zone live | Default zone fragmented | Dirty Malloc Small |
| --- | ---: | ---: | ---: | ---: | ---: |
| Previous Kui | 94,824 | 5,872 | 8,306 | 4,778.5 | 13,248 |
| Kui | 94,744 | 5,744 | 8,291.5 | 4,880.5 | 13,328 |
| GPUI | 94,608 | 2,752 | 9,675.5 | 2,399 | 12,280 |
| Kui, eager validation | 96,080 | 6,944 | 8,429 | 4,895.5 | 13,472 |

The process saved eight resident 16 KiB executable pages relative to previous Kui, but its default zone fragmentation rose 102 KiB. Against GPUI the new build had 1,384 KiB less live data in the zone, 2,481.5 KiB more fragmentation and 2,992 KiB more executable pages resident. Fragmentation includes unused space on pages that still contain live allocations. This measurement cannot establish how much a different allocator could recover.

The [instrumented allocation stacks](../tools/ui-comparison/footprint-run/attribution.csv) give call sites for live records up to 64 bytes. At idle Kui had 34,972 such records and GPUI had 26,692. Kui's font scan accounted for 4,271, installing the main menu for 3,507 and window initialization for 5,591. The same menu and window entries for GPUI had 1 and 4,713. GPUI's Apple text system accounted for 2,028. On the dashboard Kui's text interning and buffer setup rose to 139 each from 25 each. These are separate launches with stack logging and different accounting from the all-zone heap histograms.

The font database already stores faces in a slot map. Its names and aliases are owned strings. Moving those strings into an external arena would require changing the database's ownership contract or keeping another copy. A second slot map would introduce another ID mapping for reloads.

The [font changes](../tools/ui-comparison/rss/catalog/README.md) instead keep the original slots until the first distinct rescan. The session records their IDs before comparing faces, since even an unchanged catalog can reorder slots. The scanner borrows the first face index and allocates a vector only if the file has another distinct index.

Across [ten alternating launches](../tools/ui-comparison/footprint-run/catalog.csv), Rust allocation requests per session fell from 28,095 to 27,509. Requested live bytes fell from 584,193 to 565,753. Both builds still had 4,719 live blocks up to 64 bytes, reported 686 families and found no changes on reload. In [isolated headless measurements](../tools/ui-comparison/rss/catalog/zones.csv), median default-zone fragmentation fell by 60 KiB. The [three desktop pilot pairs](../tools/ui-comparison/rss/catalog/desktop.csv) had 144 KiB higher RSS. These measurements show why the allocator census alone cannot predict window memory.

### AppKit menus

The [native menu check](../tools/ui-comparison/menu/README.md) exposed a repeatable leak. Reinstalling the standard Edit menu grew its row count from 13 to 17 to 21. Kui now removes duplicate hidden shortcuts with the same action, key and modifiers, and trims trailing separators from the system-added portion. Restores kept all 13 rows, including five distinct system actions. Apps that declare their own bar first avoid constructing an unused standard menu tree. This saved a median of 52 live allocations in the custom-menu check.

The standard benchmark app still installs Edit, Window and Services. The GPUI sample has an empty menu bar. AppKit's automatic Edit setup loads shared system symbols, including 1,322 small allocations in a symbol alias dictionary. [Omitting Edit](../tools/ui-comparison/menu/no-edit.csv) saved 680 KiB of median RSS and lost native Dictation and Emoji shortcuts. That experiment is excluded from Kui and from the performance comparison.

### Metal renderer

The direct path now defers wgpu bind group layouts, pipeline layouts and samplers until first use. Fallback and capture can pay this cost later. In [four isolated rotations](../tools/ui-comparison/footprint-run/layout-pilot.csv), resident executable size fell by 112 KiB while median process RSS was unchanged. A separate trial removing device polling saved little and risked missing wgpu callbacks. Device polling stays enabled.

A [128 × 128 CPU atlas experiment](../tools/ui-comparison/footprint-run/small-atlas-verify.csv) kept the text checksums but forced the dashboard to grow to 512 × 512 instead of 384 × 384. The final code keeps the 256 × 256 CPU page and its original shelf packing. Metal mirrors only the occupied rows on that initial page, rounded up to a power of two with a 16-row minimum. A taller shelf triggers a full upload into a new texture. UV normalization uses the actual texture height. In [two exploratory rotations](../tools/ui-comparison/footprint-run/atlas-pilot.csv), this reduced idle graphics memory by 128 KiB relative to the deferred-layout build. The pilot names are `layout` for deferred layouts, `short` for the shorter texture and `small` for the rejected smaller CPU page.

## Checks and interpretation

The [main load audit](../tools/ui-comparison/footprint-run/audit.csv) accepted 338 windows and retried seven. All accepted windows started at or below 15% host CPU with no compiler detected before or during the run. The 237 desktop windows including warmups had median background CPU of 8.87%, maximum 14.09%, after subtracting the measured app's process tree. The other diagnostics use a 30% cap on total CPU including the probe. Four desktop attempts exceeded the background limit and three short headless checks reported 100% busy, the value the guard also uses for unchanged CPU counters.

[Twenty rendering checkpoints](../tools/ui-comparison/footprint-run/verify.csv) matched through frame 1,440 across five scenes. All four headless text fingerprints matched across ten alternating trials. The [median headless timings](../tools/ui-comparison/footprint-run/labels.csv) went from 11.50 to 11.30 µs for unchanged text, 44.35 to 44.05 µs on new labels, 80.50 to 77.95 µs on revisits and 70.95 to 70.45 µs for mixed scripts. These timings exclude windowing and presentation.

The desktop suite used the same 640 × 560 windows at 2×, warmed caches, verified GPUI glyphs and captured each window after timing on the third rotation. Each launch warmed up for 600 ms and measured for 1.5 s. Three rotations covered six executables on seven scenes, plus three reversed rotations for both Kui versions and GPUI on idle and both text scenes. Each median weights every launch equally. Callback p95 is nearest rank per launch followed by the median across launches. The longer runs used all six orders of the three primary builds. In the diagnostic CSVs `after` and `kui` denote the new build.

CPU per update divides process CPU by measured callbacks. The benchmark sums Electron's process tree, for which a simultaneous lifetime peak is unavailable. The first view marker precedes display. Physical footprint includes graphics charges and differs from RSS, which includes resident shared pages. App callbacks, GPU submissions and actual presentation are timed separately. These measurements cover one Mac and cannot establish input-to-photon latency or behavior on other platforms.
