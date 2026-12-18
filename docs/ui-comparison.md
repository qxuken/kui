# GPUI, iced, egui, Kui and Electron on Apple silicon

18 December 2026 · MacBook Pro M3 Pro, 12 CPU cores, 36 GB · macOS 27.2.1 arm64 · Rust 1.100.1 · AC power

[Post-cleanup measurements](ui-comparison-cleanup.md) · [Window captures](../tools/ui-comparison/cleanup-run/screenshots/README.md)

[Prior memory and update measurements](ui-comparison-pacing.md)

[First Metal results and three sample apps](ui-comparison-metal.md)

**Correction.** My first GPUI build used its no-op macOS text backend. I withdrew its idle and text results. The [corrected comparison](ui-comparison-profiles.md) uses Core Text and checks glyph pixels. The [first Kui optimization study](ui-comparison-followup.md) preserves the within-Kui measurements.

For a Kawoosh or Carnet style desktop app I would keep Kui. It did the least CPU work on a grid built out of individual layout elements. Picking a framework from that result alone would give the wrong advice for a different screen.

For a new Rust form or workflow app I would start with iced if its accessibility story passes the product requirements. For an embedded inspector I would start with egui. For a desktop version of an existing web product I would cost out Electron first. Its runtime overhead was substantial here, but so is replacing a working editor, design system and test suite.

[Reproduction guide and source](../tools/ui-comparison/README.md) · [Full results](../tools/ui-comparison/results.csv) · [Raw launch data](../tools/ui-comparison/runs.jsonl)

## A small window at rest

The four valid probes displayed the same 25 worker labels. Time starts before spawning the process and ends at the first completed application view callback observed by the parent. Frameworks perform different amounts of work before that callback. Layout, GPU submission and actual display can still be pending. Treat this as a startup milestone only.

| Default stack | First view ms, median (range) | Physical footprint MiB | RSS MiB | Idle CPU, % of one core |
| --- | ---: | ---: | ---: | ---: |
| iced 0.14.0 | 143 (134–174) | 37 | 94 | 0.10 |
| egui + eframe 0.38.1 | 186 (172–187) | 57 | 111 | 0.11 |
| Kui native alpha.91, 92150511 | 196 (194–224) | 52 | 104 | 0.10 |
| Electron 45.8.2, plain JS | 331 (323–332) | 89 | 366 | 0.88 |

All four went quiet with zero additional application view calls in the measured idle intervals. An immediate-mode API does not force a busy loop. The small idle CPU differences among Rust apps are too small to guide a purchase or predict battery life.

Electron used four processes. Measuring only the main process would miss much of the cost. Summing RSS can count shared pages repeatedly, which particularly affects Electron. Its idle ratio to Kui is **1.7× by physical footprint and 3.5× by RSS**. Physical footprint is the macOS accounting charge, which can include graphics allocations. Neither figure measures just heap memory or total system cost. Active and idle memory are separate snapshots, never peaks.

## How much CPU does the app spend to keep up?

Each cell below is a median across three launches. CPU milliseconds per update sum user and system CPU across threads and processes over the sample, then divide by application view calls. CPU work can overlap, so these times cannot be subtracted from a display interval to calculate spare time. Intervals measure spacing between application markers. An 8.33 ms interval corresponds to 120 updates per second.

### 25 changing text rows

Every update replaces all 25 strings with new ASCII counters. This exercises changing content, shaping, layout and rendering. It leaves out caret movement, selections, IME, bidirectional text, wrapping and syntax highlighting.

| Stack | CPU ms/update (range) | Updates/s | Interval p50 / p95 ms | CPU % | Footprint / RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Kui | 2.00 (2.00–2.22) | 119.2 | 8.33 / 8.98 | 24 | 215 / 149 |
| egui | 2.50 (1.53–2.87) | 118.0 | 8.31 / 9.03 | 29 | 241 / 112 |
| iced | 3.24 (3.01–3.55) | 119.2 | 8.32 / 8.74 | 39 | 222 / 94 |
| Electron DOM | 6.58 (6.45–7.14) | 119.9 | 8.30 / 9.30 | 79 | 251 / 387 |

egui had the widest run-to-run variation, including a run cheaper than any of Kui's. Electron kept pace with the others here using about three times Kui's CPU per update. A simple frame-rate graph would hide that difference.

### 10,000 changing cells

The original GPUI grid runs remain useful because the scene contains no text. A 100 × 100 grid fills a 500 × 500 logical area. Every cell changes color every update. GPUI builds flex divs, iced uses styled containers around spaces, egui allocates a hover-sensitive rectangle per cell, Kui emits flat leaves and Electron mutates retained DOM styles. These APIs differ in layout, interaction and bookkeeping. There are no clicks, scrolling, virtualization or per-cell text.

| Stack | CPU ms/update (range) | Updates/s | Interval p50 / p95 ms | CPU % | Footprint / RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Kui | **2.70** (2.46–2.96) | 118.5 | 8.32 / 9.13 | 32 | **180** / 110 |
| iced | 3.80 (3.68–3.85) | 118.0 | 8.32 / 9.03 | 45 | 226 / **99** |
| egui | 3.97 (3.85–4.10) | 118.6 | 8.32 / 8.88 | 47 | 261 / 127 |
| GPUI | 6.80 (6.57–6.84) | 119.9 | 8.33 / **8.37** | 82 | 200 / 140 |
| Electron DOM | 15.68 (15.55–15.71) | 100.6 | 9.90 / 10.80 | 158 | 339 / 487 |

Kui used 60% less CPU per update than GPUI here, yet GPUI had the tightest callback timing. The difference between iced and egui is small. The Electron implementation spent more than one full CPU core and still produced fewer updates. These are observations of the chosen implementations. A heat map is an excellent reason to question whether 10,000 independently laid-out elements are useful at all.

## What changes when you change the implementation?

Three more launches per variant, in a separate batch. These comparisons test specific choices, not a fully optimized leaderboard. The time gap between batches makes small differences especially uncertain.

| Change | CPU ms/update | Updates/s | Physical footprint MiB |
| --- | ---: | ---: | ---: |
| GPUI grid, divs → canvas quads | 6.80 → **2.77** | 119.9 → 118.6 | 200 → 160 |
| egui grid, per-cell allocation → one painted area | 3.97 → **3.51** | 118.6 → 118.0 | 261 → 260 |
| Electron grid, DOM → Canvas 2D at device scale | 15.68 → **7.26** | 100.6 → 120.5 | 339 → 304 |
| Kui changing text, 64 → 4 MiB estimated cache budget | 2.00 → **2.35** | 119.2 → 118.6 | 215 → 170 |

**The GPUI result changes the decision.** For a heat map, direct GPUI painting and a full Kui grid were effectively tied in CPU per update. GPUI eliminated most of the cost of its div implementation. Electron regained the display cadence. Direct painting leaves the app responsible for any per-cell hit testing, navigation or semantics it needs. An iced canvas and a Kui image or fragment would be separate implementations. I did not measure those paths.

**Kui's most actionable result is memory.** A lower [shaping cache budget](../crates/kui-core/src/text.rs#L256) saved about 45 MiB of both RSS and physical footprint on a stream with little reuse. CPU rose by about 18% at the median. The default is an eviction estimate, not a memory reservation. I would expose this as a per-workload choice for log views and live telemetry. A document that revisits text while scrolling could lose more CPU to reshaping. I would leave the global default alone pending that test.

[Secondary raw data](../tools/ui-comparison/variants.jsonl). Newly built Rust variants had especially slow first launches, up to 632 ms. Their startup timings are not mixed into the warmed baseline. One Electron variant run logged a macOS helper resource sandbox warning. All three produced four-process samples and continuous callbacks. The earlier failed Electron console-listener smoke test was fixed before data collection.

## Build and delivery costs

| Stack | Clean release | App rebuild | Local executable or runtime |
| --- | ---: | ---: | ---: |
| GPUI without macOS text rendering | 43.1 s | 0.85 s | 10.2 MiB |
| iced | 26.2 s | 1.49 s | 10.2 MiB |
| egui | 32.9 s | 0.62 s | 14.1 MiB |
| Kui | 52.0 s | 1.16 s | 17.2 MiB |
| Electron | No application compilation here | Reload renderer or restart main | 254 MiB Electron.app |

[Build observations](../tools/ui-comparison/builds.jsonl) come from independent empty Cargo targets with dependencies fetched in advance. One clean release build each, then median of three app-only rebuilds after touching the source. This measures compile and link time on a tiny program. It excludes dependency downloads, IDE analysis, real edits to a framework, debug profiles, signing and packaging. Kui took twice as long as iced from an empty target. egui rebuilt fastest on a warm target. Neither result predicts iteration speed in a large workspace.

Electron uses plain JavaScript here. Installing its prebuilt runtime is a download and extraction step. Comparing that against compilation would confuse two different operations. For scale, the **uncompressed runtime bundle** occupied about 254 MiB by `du`, including Chromium, Node, helpers and resources. Rust sizes are regular release executable file lengths before packaging. These figures have different boundaries and do not estimate installer or update download sizes.

## What building a real application feels like

These are engineering judgments based on the pinned source, documented APIs and implementing the probes. They are separate from the measurements. The Rust frameworks all draw their own controls. Native windows alone do not buy macOS control behavior, keyboard conventions, accessibility or text fidelity.

| What you are implementing | GPUI | iced | egui | Kui | Electron |
| --- | --- | --- | --- | --- | --- |
| Click changes a value | Listener mutates an entity and calls `cx.notify()` | Button emits a typed message, `update` changes model, `view` rebuilds | Branch on `.clicked()` and mutate directly | Attach message to node, decode in `on_event`, rebuild `view` | DOM listener mutates state or dispatches into a chosen library |
| Background search | Spawn work, update a surviving entity via context | Return a `Task`, subscribe to ongoing streams | Worker publishes results and requests a repaint | Worker sends data and wakes runner, or use channels | Web workers, utility processes and an IPC bridge for desktop services |
| Long list | `uniform_list` and variable-height `list` | Window the data or supply a custom widget for huge lists | `ScrollArea::show_rows` for uniform rows, calculate visible range for varying heights | Virtual rows, measured `RowHeights`, keyed state | DOM virtualization library or manual visible range |
| Text editing | Core offers input primitives, expect component work | Stock input and editor widgets | `TextEdit`, suitable for tool panels | Core editing, shaping, IME and accessibility data, plus Kit | HTML controls, contenteditable and mature editor libraries |
| Drawing | Styled divs, custom elements, canvas and quads | Layout widgets, optional Canvas and shaders, wgpu and tiny-skia paths | Immediate layout, painter, meshes and callbacks | Flat nodes, text atlas, quads, paths, image buffers and fragments | CSS, SVG, Canvas, WebGL and WebGPU |
| Programmatic accessibility | AccessKit with IDs, roles, names and actions | No comparable platform bridge found in the tested default dependency graph | eframe enables AccessKit by default | Desktop AccessKit by default, inspectable semantic tree | Chromium accessibility tree, use semantic HTML |
| Tooling and tests | Entity tests, test executor, inspector feature | Direct model tests, task boundaries, debug tooling | Inspect UI state, test through synthetic input | Headless drivers, recorded input, traces, accessibility snapshots | Chromium DevTools, browser tests plus separate main-process and IPC tests |
| Reach beyond desktop | WebAssembly, experimental iOS | Web | Web, Android through eframe | Web and phone hosts, several language bindings | Reuse web UI in browsers, replace Electron-specific APIs |

### GPUI

I would pick it for an editor with independent panes, command routing, focus scopes and background work. Entities give each long-lived object a home. Styling stays near the view, and the update path can be local. The price is learning ownership across `App`, `Context<T>`, `Window`, entities and asynchronous work. Forgetting to notify can leave stale UI. Styling a div as a button is easy. Providing keyboard activation, focus, semantic actions and disabled behavior takes deliberate work. Budget for a component layer. The framework powering Zed does not give you Zed's editor for free.

[GPUI documentation](https://gpui.rs/docs/) · [Accessibility contract](https://gpui.rs/docs/app/accessibility/) · [Release and platform notes](https://github.com/zed-industries/gpui)

### iced

I would pick it for a download client, settings app or business workflow. Message handling is easy to review and test, and asynchronous effects have an explicit place. The overhead shows up in nested message mapping and in custom controls that need to coordinate state, layout, event handling, overlays and drawing. A table is not automatically a virtual list. The resolved `iced_widget` 0.14.2 `Table::new` loops over supplied rows and constructs cells. Passing the whole database to it is a bad starting point. For a screen-reader requirement, prove navigation and editing on the target OS before committing. Keyboard support alone is insufficient.

[iced guide and experimental status](https://docs.rs/iced/0.14.0/iced/) · [Stock widgets](https://docs.rs/iced/0.14.0/iced/widget/) · [Backends](https://github.com/iced-rs/iced)

### egui

I would pick it for an inspector, profiler or control panel inside another renderer. The shortest path from a local variable to a working editor is often one widget call. Embedding can avoid the entire eframe window stack measured here. The harder cases involve stable IDs after reordering, dependent sizes, multi-pass layout and coordinating state across many screens. Keep irreversible effects out of code that might run again during layout. A polished platform-specific product is possible, but custom interaction design and styling can eat the initial time savings.

[egui architecture](https://docs.rs/egui/latest/egui/) · [eframe features](https://docs.rs/eframe/latest/eframe/) · [Row virtualization](https://docs.rs/egui/latest/egui/containers/scroll_area/struct.ScrollArea.html)

### Kui

I would pick it when one interaction model must work across Rust, Lua, Node/JSX and a C ABI, or when replay and headless inspection are product requirements. Messages cross the shared frame representation as data. That makes frontend parity and tests unusually practical. It also means a Rust-only feature may need a representation, conversion, identity rules, binding tests and renderer support. Stable keys matter. The cost of maintaining those layers is real, and alpha version churn is a bigger bet for an outside team than for the maintainers. The defaults include audio, dialogs, image codecs and accessibility. Review those defaults before treating the binary size as a floor.

[App contract](../crates/kui-native/src/app.rs) · [Widgets](../crates/kui-core/src/widgets.rs) · [Accessibility design](adr/0001-accessibility-as-data.md) · [Phone qualification gaps](mobile-support-matrix.md) · [Renderer limits](status.md)

### Electron

I would pick it for an established web product or a document-heavy app that needs browser layout, rich editing, international text and extensive tooling. The measured baseline already pays for Chromium and Node without React, a bundler or user extensions. In return, a renderer edit can be a reload. Main-process changes still need a restart. Blocking either UI thread, sending large objects over IPC, or retaining a huge DOM can destroy that advantage. Use a narrow preload API, keep isolation and sandboxing enabled, validate IPC callers and plan frequent runtime upgrades. Plain DOM was deliberately the baseline so a UI library did not take the blame for runtime costs.

[Process model](https://www.electronjs.org/docs/latest/tutorial/process-model) · [Performance](https://www.electronjs.org/docs/latest/tutorial/performance) · [Accessibility](https://www.electronjs.org/docs/latest/tutorial/accessibility) · [Security checklist](https://www.electronjs.org/docs/latest/tutorial/security) · [Packaging](https://www.electronjs.org/docs/latest/tutorial/application-distribution)

## Where I would invest next in Kui

1. **Profile the time before the first view.** Kui had the slowest median among these Rust probes. Instrument process entry, font setup, window creation, GPU initialization, first submit and first visible present separately. The repository's [paired startup study](startup-performance.md) already found that font catalog work was meaningful. The present results alone cannot identify the remaining cause.
2. **Test the cache on a mixed workload.** Run a scrolling log next to a stable editor, then scroll back. Record hit rate, evictions, total memory and long pauses over minutes. A two-second stream says little about reuse.
3. **Protect the flat layout path and measure interaction.** Repeat the grid with actual keyboard traversal, pointer movement, semantic nodes and partial changes. The current full-update test favors low per-node cost and does not reward selective invalidation.
4. **Benchmark a real editing path before switching frameworks.** The [existing Carnet audit](app-performance.md) recorded about 0.96 ms median work for cell typing in one patched run, with 1.12 ms p95. The same audit found a 10,000-line edit plus accessibility snapshot still took 8.96 ms, more than one 120 Hz interval. They are different workloads on earlier revisions. Neither can be ranked against the five label probes.

## Measurement limits

- Fresh processes, warm OS and shader caches after smoke tests, one display session, 640 × 560 requested window size, default framework features, no release LTO overrides. Three rotated launches per stack per scene. Each discards 600 ms after the first marker, measures 1.5 seconds and records ending memory. Median p95 means the median of three within-run nearest-rank p95s. No battery, GPU execution or input-to-photon measurements.
- The probes request updates via GPUI's animation frame, iced window frames, egui repaint, Kui request frame and browser animation frames. The Rust probes timestamp at the end of the application view and write one line. Electron timestamps after updating the DOM or Canvas, and forwards through the main process. That bridge adds overhead. A framework can build a view without presenting it. The short window and sampling boundaries can yield slightly more than 120 callbacks per second.
- Defaults differ in fonts, line layout, theme, graphics backend, background services and antialiasing. The intended geometry and changing content match. There was no pixel-level equivalence test. The tests do not measure long-term leaks, very large documents, many windows, JS frameworks, Kui bindings, browser targets, mobile, Windows or Linux.
- The limited sample counts support workload-specific conclusions. Treat close results as ties. Several measurements would change if a secondary window were covered, the display refresh policy changed, or other programs competed for CPU.
