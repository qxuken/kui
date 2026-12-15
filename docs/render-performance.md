# Render pipeline measurements

14 December 2026 · Apple M3 Pro · Metal · Rust 1.99.1 · baseline [7424cc5b](https://github.com/qxuken/kui/tree/7424cc5b)

The [application audit](app-performance.md) follows these measurements through Carnet, Kawoosh, editor access, C snapshots and image uniforms.

From the checkout root, run the [offscreen workload](../scripts/render-cost.rs) with the pinned Rust toolchain and Nushell. The optional Git revision builds a second, compatible renderer against the current core and dependencies. Comparison mode also needs tar. Without a revision the script measures only the checkout and prints capture hashes.

```sh
KUI_MAPPED_FRAMES=1 sh scripts/render-cost.sh 7424cc5b
KUI_MAPPED_FRAMES=0 sh scripts/render-cost.sh 7424cc5b
```

Both GPU columns are wall-clock durations in microseconds. Submit starts before `render_to` and ends when submission returns. Total includes the subsequent blocking device wait. These measurements exclude presentation and vsync. The target is offscreen RGBA8. The synthetic mask cases stress command encoding using a dummy atlas texel. Text rows use shaped text and actual glyphs.

## Measurements

The CPU rows in comparison mode use the current core only. For a before/after comparison, build the same workload separately against each revision. Alternate the binaries on an idle machine with the same power settings. These results use five runs. Each run measures 15 pairs of full builds, changing the order of the width animation, and 15 sets of 100 in-window pointer misses. The tables report medians of run medians.

| Clipped color cycles | Width first before, µs | Width first after, µs | Width last before, µs | Width last after, µs |
|---|---:|---:|---:|---:|
| 500 | 155 | 153 | 202 | 159 |
| 1,000 | 307 | 307 | 485 | 320 |
| 2,000 | 624 | 646 | 1,312 | 642 |
| 4,000 | 1,393 | 1,342 | 4,081 | 1,386 |
| 8,000 | 3,393 | 3,277 | 14,077 | 3,436 |

A miss across 10,000 clickable rows measured **34,524 → 269 ns**. Building the entire frame with no pointer queries took **1,463 → 1,477 µs** over 15 warm samples per run. The first two searches still scan directly. On this host a counting allocator measured an extra 64 bytes on the first query and 10,000 bytes on the third query. Both allocations were reused by later frames. From the third frame onward, both versions requested 1,070,000 bytes in 20,000 allocations per frame.

### Matched GPU frames

Running entire binaries in sequence gave unstable timings under concurrent builds. For example, the same baseline groups case took between 448 and 1,306 µs to submit. The tables below use a separate comparison that alternates **every frame**. Both renderer revisions use the same current core, device, queue, target and display list. Each run alternates the order over 61 pairs after five warmups. The tables report medians of three run medians in µs. All 11 captured workloads matched byte for byte on both upload paths.

#### Mapped buffers

| Workload | Submit before | Submit after | Total before | Total after |
|---|---:|---:|---:|---:|
| 10,000 solids, 100 visible | 116 | 48 | 458 | 305 |
| 1,000 crops of one texture | 137 | 46 | 484 | 333 |
| Texture change every ten crops | 168 | 76 | 495 | 347 |
| Texture change every crop | 316 | 300 | 699 | 677 |
| 60 background and mask text rows | 61 | 29 | 445 | 366 |
| 60 background and LCD text rows | 63 | 29 | 464 | 374 |
| 10,000 solids, all visible | 108 | 91 | 478 | 459 |
| Solid and mask runs of 20 | 249 | 103 | 769 | 489 |
| Alternating solid and mask | 2,648 | 113 | 5,242 | 529 |
| 1,000 draws of one fragment | 226 | 220 | 601 | 590 |
| 1,000 sibling groups | 411 | 312 | 874 | 772 |

#### Queue uploads

| Workload | Submit before | Submit after | Total before | Total after |
|---|---:|---:|---:|---:|
| 10,000 solids, 100 visible | 289 | 79 | 694 | 394 |
| 1,000 crops of one texture | 167 | 70 | 510 | 348 |
| Texture change every ten crops | 194 | 100 | 547 | 385 |
| Texture change every crop | 334 | 322 | 726 | 716 |
| 60 background and mask text rows | 122 | 85 | 532 | 441 |
| 60 background and LCD text rows | 114 | 79 | 559 | 433 |
| 10,000 solids, all visible | 254 | 239 | 683 | 666 |
| Solid and mask runs of 20 | 388 | 244 | 965 | 688 |
| Alternating solid and mask | 2,787 | 288 | 5,552 | 773 |
| 1,000 draws of one fragment | 298 | 293 | 717 | 718 |
| 1,000 sibling groups | 502 | 404 | 1,050 | 947 |

The queue fragment control was essentially flat at 717 → 718 µs total. The no-query CPU frame remained about 1% slower in the final sample, with overlapping run ranges (1,436–1,478 and 1,475–1,483 µs). Keep both controls in future runs.

### Investigating the two regressions

The first mapped comparison showed a total of 1,099 → 1,123 µs for 1,000 siblings and 875 → 895 µs for alternating textures. On the queue path siblings took 1,250 → 1,293 µs. Both effects shrank on repetition. We kept both workloads as controls and measured the encoding changes separately. Each cell below compares submission against the same baseline within that experiment, in µs, over five runs of 121 measured pairs per mode.

| Change | Siblings mapped | Siblings queue | Alternating mapped | Alternating queue |
|---|---:|---:|---:|---:|
| Initial implementation | 414 → 419 | 496 → 499 | 314 → 314 | 334 → 336 |
| Bind the vertex buffer once per pass | 386 → 293 | 467 → 371 | 298 → 292 | 323 → 321 |
| Also resolve texture bindings during preparation | 388 → 295 | 482 → 379 | 303 → 291 | 338 → 327 |

The sibling scene used to bind the same vertex buffer once per child and once per composite. It now binds twice across the two passes. Alternating textures still require a draw per image. Encoding now uses a prepared binding index and retains the pipeline across adjacent images. The alternating case was close to noise in the initial repeat, so the small timing differences should be rechecked on other devices.

## What changed

- The display list retains its original coordinates and side tables. The renderer skips untransformed solids entirely outside the final projection. It maps draw ranges to packed instance offsets only when culling removed something. The 10,000-row case writes 100 instances, reducing uploads from 1,920,000 to 19,200 bytes. Expanding the physical projection to 180 rows writes 180 instances. Shadows, turns and opacity groups keep conservative behavior.
- Ordinary frames pack directly into a mapped slot or queue staging memory. Group frames retain scratch storage so the renderer can patch LCD coverage, group offsets and fallback opacity. The public 192-byte instance and host shader interface are unchanged.
- Adjacent crops sharing a texture bind can draw together. A thousand instances of one image need one draw. Switching every ten needs 100. Switching every instance still needs 1,000. On Metal, specialized solid and mask runs of 48 or more stay separate. Short mixed spans use the general pipeline. This heuristic is based on the measured row lengths and should be retested on other adapters.
- A frame resolves each distinct fragment pipeline once. Only the per-handle initialization waits for shader compilation. Consecutive fragments with the same pipeline and bound image still select their individual parameter offsets. Group planning indexes children and depths in linear time, preserving paint order. Scissored outlines and group slices search from the start of the requested span.
- A clipped animation scan indexes the final tree on lookup nine. The first matching key wins. The fast exit remains allocation-free. Nested subtree visibility checks can still visit descendants repeatedly.
- The public hit region remains 400 bytes on this target. With 128 or more hits, the third query in a frame builds one 16-byte bounding box per 16 regions. Indexed searches apply the exact shape, clip and transform rules in candidate blocks. At 10,000 regions this adds 10,000 bytes of bounds. The miss benchmark reports steady-state cost. Building the bounds eagerly moved the no-query benchmark from 1,600 to 1,698 µs. Deferring construction avoids this pass for frames that only refresh hover once.
- Paint storage uses a two-byte slot per node plus a 312-byte entry per eligible text run. With 4,096 nodes and one eligible run, the inline data needs 8,504 bytes versus 1,277,952 bytes for the old entries alone. This estimate excludes vector capacity, retained quads and allocator overhead.

## Compact instance experiment

An isolated variant omitted the node transform and inner clip on frames with identity transforms and unrestricted inner clips. A second variant also dropped the final four attributes, reducing the upload stride from 192 to 128 bytes. The prototypes kept the same allocation size and draw boundaries. All eight eligible capture hashes matched. They excluded fragments and opacity groups.

For 10,000 visible solids, total time was 1,002 µs with the production shader, 834 µs with the simplified shader and 883 µs with compact records. For 60 mask-text rows, the same variants took 669, 636 and 658 µs. These are medians of three separate runs per variant under variable load. The bandwidth savings are clear, but the compact format did not consistently improve on the simpler shader. Neither variant is enabled in production.

## Regression checks

```sh
cargo test --locked -p kui-core --lib --test host_hit --test cycle_culled --test reframe
KUI_REQUIRE_GPU=1 KUI_CAPTURE_STRESS=1 KUI_MAPPED_FRAMES=1 cargo test --locked -p kui-wgpu --lib --tests
KUI_REQUIRE_GPU=1 KUI_CAPTURE_STRESS=1 KUI_MAPPED_FRAMES=0 cargo test --locked -p kui-wgpu --lib --tests
```

The tests cover host recording lifetime, sharing a changing image across renderers, discarding an encoder, outside-window hover and captured presses, cycle visibility, sparse paint storage, block search equivalence, cropped translucent textures, fragment parameters, culling, expanded projections and group ordering. The benchmark records times separately so machine load cannot make a correctness test fail.
