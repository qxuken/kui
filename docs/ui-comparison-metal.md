# Kui on native Metal, compared with GPUI, iced, egui and Electron

18 December 2026 · MacBook Pro M3 Pro, 36 GB · macOS 27.2.1 · 120 Hz · arm64 Rust 1.100.1 release builds

[Post-cleanup measurements](ui-comparison-cleanup.md) · [Window captures](../tools/ui-comparison/cleanup-run/screenshots/README.md)

[Run the examples](../tools/ui-comparison/README.md#native-metal-and-sample-apps) · [Results](../tools/ui-comparison/native.csv) · [Individual launches](../tools/ui-comparison/native.jsonl) · [Framework features and DX](ui-comparison.md)

**Kui used less CPU per update than GPUI in all six animated scenes and all 24 matched launches.** Unchanged labels went from 0.620 to 0.408 ms per update, below GPUI's 0.487 ms. Changing text took 0.491 ms against GPUI's 0.846 ms. All three builds stayed close to 120 updates/s.

**Memory and startup still favor other frameworks in several cases.** Changing-text peak fell from 235.7 to 156.6 MiB. GPUI still used 4.3 MiB less there, and 5.5 MiB less at idle. The grid reversed the memory ranking, with Kui saving 32.9 MiB versus GPUI. The multilingual screen was effectively tied. Across equally weighted scenes, Kui's first callback arrived at 152 ms, GPUI's at 148 ms and iced's at 134 ms. The overlap between runs makes a small startup difference hard to interpret.

| CPU per update | Savings over previous Kui | Savings over GPUI | Million instructions, Kui / GPUI |
| --- | ---: | ---: | ---: |
| Changing text | 17% | 42% | 1.93 / 7.14 |
| Unchanged text | 34% | 16% | 1.41 / 2.01 |
| Service health | 25% | 38% | 2.17 / 5.91 |
| Build queue | 28% | 19% | 1.75 / 3.47 |
| Language preview | 11% | 56% | 2.16 / 8.27 |
| 10,000 cells | 8% | 81% | 18.13 / 87.01 |

Savings compare separate medians. Kui beat the prior version in 22 of 24 matched CPU trials. The two exceptions were one changing-text run and one grid run. Retired instructions fell in every active pair compared with both builds. The size of the CPU gain is less certain. For example, the three GPUI dashboard runs ranged from 0.684 to 2.229 ms/update, while the instruction counts stayed near 5.9 million.

Lower CPU cost left more headroom. GPUI still had a tighter changing-text p95 callback interval at 8.41 ms versus Kui's 8.56 ms. The median share of intervals over 12.5 ms was 0% for GPUI and 0.56% for Kui. Unchanged-text p95 was essentially equal. Neither metric directly counts dropped frames.

## Three app screens

![Service health in Kui after cleanup](../tools/ui-comparison/cleanup-run/screenshots/monitor-kui.png)

| Screen | Content at 640 × 560 points | What changes |
| --- | --- | --- |
| [Service health](../tools/ui-comparison/cleanup-run/screenshots/README.md#service-health) | 16 rows, 314 cells, including 240 chart bars for 12 services | Live totals and sample tick, latency every third update, throughput every fourth, charts every sixth |
| [Build queue](../tools/ui-comparison/cleanup-run/screenshots/README.md#build-queue) | 17 rows, 81 cells, including 14 jobs from 100,000 possible IDs | Move forward one job every five updates, keep the sixth visible row selected, refresh the footer |
| [Language preview](../tools/ui-comparison/cleanup-run/screenshots/README.md#language-preview) | 18 rows, 36 cells, including 15 samples of text, combining marks and emoji | Change every sample's five-digit suffix on every update |

The dashboard is the closest approximation here to an ordinary desktop screen. Cell counts describe visible content. Frameworks build different numbers of wrapper nodes. Each Rust probe builds its own view from a [common generator](../tools/ui-comparison/samples.rs). Electron updates a [persistent DOM](../tools/ui-comparison/electron/samples.html). The queue generates only its visible range. This measures row churn with bounded memory. It does not exercise a framework's built-in list virtualization or allocate a 100,000-record database.

All 12 services and all 14 visible jobs appear in the captures. The screens differ in font metrics and alignment. In the language preview, egui places the numeric suffix to the right of the Arabic and Hebrew samples. The other four show the digits on the left. iced uses advanced shaping for this screen. The counter position is a useful reason to test bidirectional text in a product's actual fonts and layout.

The remaining controls draw 25 changing worker labels, redraw those labels with identical content, leave them idle or build 10,000 individually laid-out colored cells. The grid deliberately stresses layout. A custom canvas can have very different costs.

## All five frameworks

The three app screens reward different optimizations. The dashboard mixes many small layout elements with partially changing text. The queue changes the visible range while preserving cell widths. The language preview continually reshapes runs with different scripts. These cases capture rendering patterns, without user input, networking, business logic or accessibility interaction.

### CPU milliseconds per update

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 0.589 | 0.491 | 0.846 | 1.668 | 0.936 | 1.555 |
| Unchanged text | 0.620 | 0.408 | 0.487 | 0.509 | 0.790 | 0.376 |
| Service health | 0.715 | 0.535 | 0.859 | 0.800 | 0.948 | 2.376 |
| Build queue | 0.658 | 0.476 | 0.588 | 0.933 | 0.768 | 1.728 |
| Language preview | 0.610 | 0.545 | 1.232 | 1.201 | 0.882 | 2.585 |
| 10,000 cells | 1.488 | 1.369 | 7.021 | 2.786 | 3.098 | 15.806 |

Kui had the lowest median CPU per callback in five of six active scenes. Electron used the least on unchanged text, where updating identical DOM content can leave very little paint work. It was the most expensive on the grid and sustained about 100 callbacks/s. egui was the second fastest of the five frameworks on the language preview. iced had the earliest pooled first callback and smallest idle footprint but used more CPU on changing labels than on the entire dashboard.

### Physical footprint at the end of the sample in MiB

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 159.5 | 156.6 | 152.3 | 222.5 | 241.1 | 251.0 |
| Unchanged text | 159.1 | 156.0 | 152.2 | 222.0 | 240.8 | 93.3 |
| Service health | 238.1 | 160.3 | 154.2 | 223.6 | 245.0 | 338.4 |
| Build queue | 235.9 | 158.1 | 153.2 | 223.9 | 244.6 | 323.6 |
| Language preview | 160.0 | 158.3 | 158.4 | 223.7 | 245.7 | 278.9 |
| 10,000 cells | 171.9 | 166.4 | 199.3 | 225.9 | 260.2 | 336.3 |
| Idle | 46.8 | 43.8 | 38.3 | 37.2 | 57.2 | 90.8 |

### Peak footprint through the end of the sample in MiB

| Scene | Previous Kui | Kui | GPUI | iced | egui | Electron |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Changing text | 235.7 | 156.6 | 152.3 | 222.9 | 246.2 | — |
| Unchanged text | 235.3 | 156.0 | 152.2 | 222.3 | 245.9 | — |
| Service health | 238.1 | 160.3 | 154.3 | 224.4 | 250.5 | — |
| Build queue | 235.9 | 158.1 | 153.2 | 224.4 | 250.2 | — |
| Language preview | 236.2 | 158.3 | 158.4 | 224.8 | 250.8 | — |
| 10,000 cells | 248.0 | 166.4 | 199.3 | 226.4 | 264.0 | — |
| Idle | 235.3 | 156.1 | 146.6 | 222.2 | 246.1 | — |

### Startup and cadence

| Framework | First view across 21 launches, ms | Text updates/s | Text interval p95, ms | Grid updates/s | Idle CPU, % of one core |
| --- | ---: | ---: | ---: | ---: | ---: |
| Previous Kui | 146.4 | 119.2 | 8.62 | 119.3 | 0.031 |
| Kui | 151.8 | 119.3 | 8.56 | 119.1 | 0.028 |
| GPUI | 147.9 | 120.0 | 8.41 | 119.9 | 0.029 |
| iced | 134.4 | 119.2 | 8.59 | 119.3 | 0.033 |
| egui | 152.8 | 119.3 | 8.61 | 119.3 | 0.028 |
| Electron | 321.7 | 120.0 | 9.40 | 99.8 | 0.242 |

The first-view column gives each scene the same weight by using the first three launches per scene. Other columns use all launches per scene. The [CSV](../tools/ui-comparison/native.csv) includes per-scene startup ranges, resident memory, kernel time, instructions, interval tails and counts.

## What direct submission buys

Four alternating pairs per scene with the **same Kui executable**. The environment variable `KUI_NATIVE_METAL=0` selects wgpu. Both modes include the smaller atlas, lazy font index and window query changes. [A/B medians](../tools/ui-comparison/metal-ab.csv) · [A/B samples](../tools/ui-comparison/metal-ab.jsonl)

| Metric | Changing, wgpu → direct | Unchanged, wgpu → direct |
| --- | ---: | ---: |
| CPU ms/update | 0.529 → 0.454 | 0.468 → 0.412 |
| Kernel CPU ms/update | 0.247 → 0.211 | 0.238 → 0.207 |
| Million instructions/update | 2.271 → 1.923 | 1.748 → 1.412 |
| Lifetime peak MiB | 234.2 → 156.5 | 233.9 → 156.0 |
| End footprint MiB | 158.0 → 156.5 | 157.7 → 156.0 |
| First view ms | 145.3 → 142.1 | 139.4 → 141.7 |

The largest saving is transient. Direct submission removed roughly 78 MiB of peak charge during both workloads. Its steady saving was 1.5–1.7 MiB. Changing and unchanged CPU costs fell 14% and 12%. First-view differences were small and went in opposite directions. The first view can also precede compilation of the native pipeline.

### Rendering and fallback

[Direct submission](../crates/kui-wgpu/src/metal/submit.rs) translates Kui's existing WGSL quad shader with Naga. It packs globals and instances into shared Metal buffers and encodes drawing and presentation on one command buffer. A completion handler guards reuse of up to three buffers. Atlas edits get a fresh texture while earlier reads are outstanding. Otherwise the renderer can upload just the dirty rectangle. Switching between renderers invalidates the other atlas mirror.

This path targets Kui-owned mapped devices on unified-memory Macs. Single-pass solids, atlas content, segments and shadows qualify. External textures, custom fragments, background compositing, groups and backdrop effects use wgpu. The regular pipelines compile on first use in eligible windows. A first transition to a complex scene can therefore add work. Oversized atlas pages above 1024², exhausted buffers and pipeline or allocation failures during encoding switch the renderer back to wgpu. The general Metal shader may cost more GPU time than specialized shaders. These measurements cover process CPU and memory, with no direct GPU timing or power measurement.

Six offscreen frames matched wgpu byte for byte, including transparent clear and successive glyph changes. Tests held three commands open, checked refusal of a fourth slot, verified atlas handoff and rejected a blur frame. The renderer tests also ran under Metal API Validation.

### Unchanged views and memory

Unchanged labels still format, lay out and draw on every requested frame. The macOS [window state cache](../crates/kui-native/src/pane.rs) avoids repeatedly asking AppKit to compute the zoom state during uninterrupted animation. Window geometry, display, focus, occlusion, fullscreen and constraint changes invalidate the reading or force a query. The frame also reuses one size reading. The [atlas](../crates/kui-core/src/atlas.rs) starts at 256² instead of 512², saving 768 KiB per initial RGBA page. Larger working sets can grow earlier. The [font catalog](../crates/kui-core/src/text.rs) delays a duplicate path index until font reload needs it.

### Where the memory went

The [changing-text trace](../tools/ui-comparison/native-memory.csv) shows the previous build at 235.7 MiB at 0.2 seconds and 159.5 MiB at 1.3 seconds. Between the 0.2 and 2.1 second snapshots, macOS's unmapped graphics charge fell from 187 to 111 MiB. Direct submission stayed at 109.5 MiB in that category at both points. The old dashboard and queue retained a high charge through the 2.1-second sample. Their larger end-of-sample savings should be checked in a longer workload.

| At 12 seconds with changing text, MiB | Previous Kui | Kui | GPUI |
| --- | ---: | ---: | ---: |
| Unmapped graphics | 111.0 | 109.5 | 105.5 |
| IOAccelerator | 3.7 | 3.9 | 6.4 |
| IOSurface | 16.8 | 16.8 | 16.8 |
| Malloc Small | 16.5 | 14.8 | 11.9 |
| Total including other categories | 159.8 | 156.8 | 152.5 |

At 12 seconds, about 2.9 MiB of Kui's remaining 4.3 MiB gap was in small allocations. Net graphics charges accounted for another 1.4 MiB. These categories guide further profiling. They do not identify individual allocations.

In the [idle trace](../tools/ui-comparison/native-idle.csv), memory at 12 seconds was 46.5 → 43.7 MiB for Kui and 38.2 MiB for GPUI. Kui's IOSurface charge was 16.8 MiB versus 11.2 MiB, a difference consistent with one 1280 × 1120 drawable including alignment. Kui's higher small allocations and lower IOAccelerator charge roughly canceled. Delaying acquisition in a separate experiment did not reliably save the drawable and added wake-up work. I kept prefetching and the existing buffering policy. Each trace follows one launch per build, so longer sessions and other displays still need testing.

## Measurement boundaries

The [suite](../tools/ui-comparison/suite.py) ran one process tree at a time with GPUI 0.3.0 and its macOS font backend verified, Kui alpha.91, iced 0.14, egui via eframe 0.38 and Electron 45.8.2. Previous Kui is the [preceding optimized build](ui-comparison-profiles.md) with the same new scenes. All results here come from fresh runs. CPU frequency, other builds on this machine and compositor scheduling varied. Medians of three or six launches can move substantially. Treat small differences as inconclusive.

There were six warmups and 153 measured launches. All six builds ran three times per scene. Previous Kui, new Kui and GPUI ran three additional times for changing, unchanged and idle labels, covering all six relative launch orders. After the first view the runner drained 600 ms of callbacks, then sampled 1.5 seconds. CPU includes all threads and descendants divided by view callbacks. One fully occupied core is 100%. A callback is an application view milestone. It does not establish that the frame was presented or measure input latency. Electron's summed footprint includes helper processes. Its lifetime peak is unavailable because individual process peaks can occur at different times.

Window captures came from the third rotation after all timed counters stopped. Each capture targeted the launched PID, with a check for near-uniform pixels below the title area. Animated counters differ because the captures do not synchronize frame numbers. The first egui worker-label capture showed dark text against the nearly black eframe clear color. I set an explicit light foreground for these three controls and replaced all nine egui label measurements and their three screenshots with a separate rerun. That rerun did not share the original interleaved order. The three app screens already specified colors, and their measurements are unchanged.
