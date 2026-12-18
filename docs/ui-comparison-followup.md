# Changing labels and startup on macOS

18 December 2026 · Apple M3 Pro, 36 GB · macOS 27.2.1 arm64 · Rust 1.100.1 · release builds with default features · Kui 92150511 versus this working tree and GPUI 0.3.0

[Original five-framework study](ui-comparison.md) · [Reproduction](../tools/ui-comparison/README.md#kui-optimization-comparison) · [Results](../tools/ui-comparison/paired.csv) · [Individual launches](../tools/ui-comparison/paired.jsonl) · [Headless runs](../tools/ui-comparison/paired-labels.csv)

**Correction.** GPUI was built without its macOS text backend. The earlier comparison to GPUI, including the pooled startup claim, is withdrawn. Use the [new three-way comparison](ui-comparison-profiles.md) for verified GPUI results. This report describes the first round of Kui changes, including its eight-layout retention policy. Its source is preserved as a [patch against 92150511](../tools/ui-comparison/round1.patch).

**Kui reached its first view earlier in all 18 matched launches against the original.** The median saving within a pair was 74 ms. For a stream of fresh labels the optimized build used 53 MiB less physical memory.

## Same-machine comparison

| Measurement | Original Kui | Optimized Kui |
| --- | ---: | ---: |
| First view, all 18 launches per binary | 266.7 ms | 184.3 ms |
| Approximate second view, all launches | 315.8 ms | 236.4 ms |
| First view, static window | 259.7 ms | 226.3 ms |
| First view, changing text | 260.0 ms | 169.5 ms |
| First view, grid | 266.8 ms | 188.5 ms |
| Idle footprint | 52.7 MiB | 46.6 MiB |
| Changing text, footprint | 214.3 MiB | 161.7 MiB |
| Changing text, RSS | 147.9 MiB | 99.6 MiB |
| Changing text, peak footprint through sampling | 291.9 MiB | 237.9 MiB |
| Changing text, CPU per update | 1.057 ms | 1.027 ms |
| Changing text, million instructions per update | 3.475 | 2.907 |
| Changing text, updates/s | 119.2 | 119.3 |
| Changing text, p95 callback interval | 8.53 ms | 8.50 ms |
| Grid, footprint | 178.9 MiB | 168.6 MiB |
| Grid, CPU per update | 1.856 ms | 1.863 ms |

Each row reports medians. The grid uses 10,000 individually laid-out cells. GPUI direct painting is much cheaper than divs, as the [first study](ui-comparison.md#what-changes-when-you-change-the-implementation) demonstrated. The grid is a regression check here.

The static and changing text windows even have the same initial labels. Treat differences between their launch distributions as a warning about noise. The second milestone adds the first two callbacks' internal timestamp difference to the parent-observed startup time. Neither measures physical presentation.

The changing-label workload used **16% fewer instructions per update** in the optimized build. CPU time fell in five of six pairs with a median paired saving of 0.054 ms. Comparing the two separate CPU medians gives a smaller 0.030 ms saving, or 3%. Kernel time alone stayed near 0.40 ms per update. The faster text code comprises only part of the process cost. All idle windows stopped requesting updates and used less than 0.1% of one core at the median.

The active footprint includes graphics resources. A diagnostic sample of the original at roughly 291 MiB showed 192 MiB charged to unmapped graphics and 59 MiB to small heap allocations. Driver allocations can outlive the upload that triggered them, then drop while the app is still running. This explains why the peak and closing measurements tell different stories. See the [earlier Metal investigation](backlog/closed-2026-09.md).

### What changed inside a real window

Four additional alternating pairs used the native [frame statistics](../crates/kui-core/src/stats.rs) for changing text. Each process printed the last 120 frames only after completing 240. All four pairs showed a shorter median and p95 for the view and total sampled work. [Phase samples](../tools/ui-comparison/phases.csv)

| Phase | p50 µs, before → after | p95 µs, before → after |
| --- | ---: | ---: |
| View construction, including shaping | 151.4 → 118.3 | 170.4 → 127.2 |
| Layout and display list | 50.2 → 48.1 | 56.5 → 51.3 |
| Render and submit | 149.1 → 151.7 | 169.0 → 169.7 |
| Total sampled frame work | **354.1 → 319.0** | **407.7 → 345.7** |

The median view cost dropped 22%. Total frame work fell 10% at p50 and 15% at p95. Rendering itself was roughly flat. Sampled work includes input and maintenance, excludes drawable wait, and does not include all AppKit, event-loop or worker-thread activity. It is a different measure from the CPU time summed across all threads above. The [next study](ui-comparison-profiles.md) examines the process-wide cost.
## Why changing text cost so much

In the original code each distinct label could leave behind a shaped buffer, layout and glyph templates. A counter stream almost never revisits the same string. It filled most of the 64 MiB estimated text budget and periodically paid for sorting entries and freeing a batch. The first study's 4 MiB cap demonstrated the memory savings but raised CPU time. In a headless profile, allocating and freeing storage, building shape spans, and resolving text direction all showed up in the hot path.

GPUI's macOS text system builds lines with Core Text when the platform's `font-kit` feature is enabled. Its line layout cache can reuse lines from the previous frame and discards unused entries as it rotates frames. See the pinned `gpui_platform_apple` 0.3.0 `src/text_system.rs` and `gpui` 0.3.0 `src/text_system/line_layout.rs`. The two stacks also have different event loops, draw scheduling, font selection and GPU submission. The original GPUI binary skipped this path entirely.

The [Kui text cache](../crates/kui-core/src/text.rs) now tracks consecutive misses in the first 1,024 plain text slots. After eight changing values it can recycle a similar, unused older layout's allocations. The full content and style key still determines a hit. Recycling reshapes the new string and recomputes layout. A bounded history gives returning values a chance to enter the normal cache. Longer content, explicit line breaks and rich text bypass the new heuristic. The global budget is unchanged.

The [shaper](../crates/kui-core/vendor/cosmic-text/src/shape.rs) skips building bidi level arrays for printable ASCII lines. That case resolves to a single left-to-right run. It still performs word segmentation, fallback, shaping and attribute handling. Other text keeps the Unicode path. The [atlas](../crates/kui-core/src/atlas.rs) starts at 512², down from 1024². Each RGBA page starts at 1 MiB per copy instead of 4 MiB. A larger working set can trigger growth sooner, up to the same 4096² limit. Growing copies only occupied shelf rows.

### Isolating the text path

Ten alternating pairs of processes. Each case draws 25 rows at 2× scale with native fonts and no window or GPU. The timer covers formatting, building, shaping, layout and display-list generation. Each process runs 400 frames per case and times the last 340. Values are medians of the per-process statistics.

| Label sequence | Frame p50 µs, before → after | Frame p95 µs, before → after |
| --- | ---: | ---: |
| Same strings | 11.6 → 11.7 | 13.9 → 15.1 |
| New counters every frame | 126.3 → 87.1 | 326.7 → 227.3 |
| 200 forward, then reverse | 123.1 → 108.4 | 285.0 → 270.3 |
| Mixed scripts and emoji | 99.8 → 79.3 | 254.2 → 196.2 |

The median changing-label frame improved **31%**. Mixed scripts improved **21%**. Both won all ten pairs. Static labels were roughly flat at the median. The first return to older values can require reshaping. The reverse workload improved overall, but its cache filled back up as values returned. The table combines the forward and reverse passes and does not establish faster individual cache misses. Cache charges are internal estimates, distinct from process memory.

Fourteen frames per case were sampled for a fingerprint of quad counts, kinds, positions and referenced glyph pixels. All compared fingerprints matched. Separate renderer checks compared 12 workloads on each of the mapped and queue upload paths with identical pixels. Those renderer checks isolated the GPU changes.

## Where startup time went

- The [launcher](../crates/kui-native/src/gui.rs) previously finished AppKit initialization before scanning installed fonts. Instrumented launches under compilation load found about 33 ms for session setup. Overlapping catalog preparation with event-loop creation left about 0.4 ms on that path. This moves work off the critical path. Apps supplying a core and hosts reusing a parked loop skip that warmup.
- [Metal pipeline setup](../crates/kui-wgpu/src/metal.rs) compiles the two specialized pipelines concurrently with the general one and joins before drawing. Host-supplied devices stay serial. A separate warm assembly probe measured 3.56 → 2.78 ms. Perturbing shader constants to provoke misses gave 184 → 141 ms across four launches per version. This was a synthetic shader test during other builds. It does not predict first install startup.
- A direct early redraw without a drawable skipped the first surface and delayed successful submission in experiments. The [window setup](../crates/kui-native/src/windows.rs) instead starts acquisition while installing window hooks. The normal draw handler runs early only when a real drawable is ready and there is no pending file open. Pumped and deferred hosts keep their existing schedule. Three instrumented trials confirmed successful first submission. The ordinary redraw remains available for subsequent events.

## Confidence and scope

These results use one Mac and default-feature release binaries. One warmup launch per binary precedes six rotations per scene. Each rotation compares the three apps in a different order. The timer starts before spawn. After the first application view marker, the parent drains markers for 600 ms, samples for 1.5 seconds and reads memory. The three workloads are the same 640 × 560 windows as the original study. The baseline was rebuilt from the original source revision with the probe lockfile. Other desktop activity and unrelated builds continued during some tests. Startup ranges appear in the CSV. Compare binaries within this batch. Absolute times are not interchangeable with the earlier measurements.

The follow-up reruns Kui and GPUI only. No GPU completion trace, physical display latency, long-session retention study, or cross-platform benchmark was collected. The tested text streams do not substitute for profiling a full editor.

Targeted checks included the core library, atlas turnover, images, cache budgets, editing, font features, wrapping and text direction, the private shaper rendering harness, native library and lifecycle tests, and GPU tests. The whole workspace suite was not run. One personal dictionary test and three upstream doctests were ignored by their suites.
