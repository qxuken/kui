---
status: proposed
date: 2026-12-26
---

# One canvas node can paint many shapes

## What shipped

The ADR remains a draft. Alpha.93 shipped canvas layers in Rust, Lua,
Node/TypeScript, C and Odin. In Rust, `Drawing::record` records immutable
layers and `Ui::canvas` paints them in order in one clipped node. The
[canvas tests](../../../crates/kui-core/tests/canvas.rs) cover placement
and clipping. [Solar Shift](../../../examples/lua/apps/solar-shift/README.md)
exercises sprites under the Lua runner.

The [wgpu renderer](../../../crates/kui-wgpu/src/sprites.rs) supports
persistent sprite buffers. Hosts consuming raw C quad lists need streamed
sprites because that ABI omits the sprite side table. See
[bindings and migration](#bindings-and-migration) for handle lifetimes.
The [review benchmarks](#review-benchmarks) include experiments and
machine-specific timings.

## When the runner owns the window

[ADR 0025](../0025-the-image-is-the-canvas.md) covers an app that has
pixels. [ADR 0076](../0076-an-island-is-a-window-the-host-draws.md)
covers a game with its own renderer that wants to place Kui in the world.
A runner app may already know the positions, colours and sprite indices
of thousands of objects. Making a layout node per object is expensive.
Rasterizing them in Lua and transferring a whole screen of pixels each
frame also discards useful geometric information.

Like a [cell grid](../../../crates/kui-core/src/cells.rs), a canvas gives
a dense scene one place in layout, input and accessibility. The app picks
individual objects. Use ordinary nodes for independently focusable
controls and text.

## What to borrow

- [GPUI's canvas](https://docs.rs/gpui/latest/gpui/fn.canvas.html) lets
  application code see resolved bounds during painting. Calling Lua then
  would introduce guest callbacks after view construction and complicate
  replay. Here a drawing is recorded synchronously before layout.
- [Iced's geometry cache](https://docs.iced.rs/iced/widget/canvas/type.Cache.html)
  illustrates the value of caching static content. Kui lets the author
  retain independent layers and invalidate each when its inputs change.
- [LÖVE's Lua graphics bindings](https://github.com/love2d/love/blob/main/src/modules/graphics/wrap_Graphics.cpp)
  accept positional arguments in native functions. Its
  [automatic batching](https://github.com/love2d-community/love-api/blob/master/modules/graphics/Graphics.lua)
  groups compatible draws, and a [SpriteBatch](https://love2d.org/wiki/SpriteBatch)
  lets a game keep many sprites for a sheet together. In Kui one call
  appends one typed command without building a Lua table per shape.
  Consecutive sprites can share a sheet lookup. Keep painter order even
  when sorting by texture could reduce draws.

A drawing can mix ordinary commands and persistent buffers. Paint expands
ordinary commands into quads. A persistent buffer emits one marker in
paint order and the renderer issues one instanced draw in the same pass.

## Recording and placement

~~~lua
local w, h, rgba = kui.images.load("ship.png")
local ship
local sky = drawing(function(p)
  p:rect(0, 0, 640, 360, 0x172130ff)
  p:segment(0, 320, 640, 320, 2, 0x7090b0ff)
end)

function view(env)
  if not ship then
    ship = env.add_image(w, h, rgba)
    rgba = nil
  end
  local actors = drawing(function(p)
    p:sprite(ship, 0, 0, w, h, (env.now * 80) % 640, 120, 64, 48)
  end)
  env.request_frame_for("game")
  return canvas {
    key = "game", width = 640, height = 360, layers = { sky, actors },
  }
end
~~~

Rust uses [`Drawing::record`](../../../crates/kui-core/src/canvas.rs)
and [`ui.canvas` or `ui.canvas_keyed`](../../../crates/kui-core/src/ui.rs).
The [Lua recorder](../../../crates/kui-lua/src/canvas.rs) expires when
the function returns or raises. The immutable drawing owns its commands.
No guest function, atlas coordinates or frame clip indices survive in it.
The Lua userdata is small even for a large command buffer. On creation
the binding reports reserved bytes to the running Lua 5.5 collector in
chunks, since one step can do only bounded incremental work. Placement
and replay share the same buffer without charging for it again.

| Call | Meaning |
| --- | --- |
| `p:rect(x, y, w, h, rgba [, radius])` | Filled rectangle with optional rounded corners |
| `p:segment(x, y, u, v, width, rgba)` | Line between the two endpoints |
| `p:area(points, baseline, color [, dx [, dy]])` | Fill from a series run or ordered `{x, y}` pairs to a horizontal baseline. Offsets move the points only. |
| `p:sprite(id, sx, sy, sw, sh, x, y, w, h)` | Nearest-sampled crop in source texels scaled to a destination rectangle |
| `p:sprites(id, frames, instances)` | Ordered placements from one sheet, recorded in a single call |
| `p:buffer(id, buffer [, shader [, params]])` | Persistent sprite instances with an optional WGSL vertex function |

Colours use `0xRRGGBBAA`. Destination coordinates use logical pixels
relative to the canvas's top left. Give it dimensions or use `"grow"`.
Size-dependent layers can use the viewport or an `on_layout` result.
The recorder rejects invalid geometry and more than one million primitives
per drawing. Each sprite counts individually. A separate limit of one
million applies to frame definitions, even for empty placement lists.
Area fills count each point and require nondecreasing x coordinates. An
error discards the partial drawing, including an argument conversion
error caught by `pcall` inside a Lua drawing callback.

The [tree](../../../crates/kui-core/src/tree.rs) indexes a frame store
of shared layers. [Extension replay](../../../crates/kui-core/src/runtime/replay.rs)
and [departures](../../../crates/kui-core/src/depart.rs) retain their own
references. [Paint](../../../crates/kui-core/src/runtime/emit/canvas.rs)
intersects the rounded canvas with the inherited clip, culls invisible
items and emits the layers between the node's background and border.

[Captured drawings](../../../crates/kui-cli/src/testing/drawing.rs) store
each shared image and sprite buffer once per packet. Replay reuses their
storage and preserves each draw's crop and parameters. When multiple
draws share shader source, packet version 2 refers back to the earlier
draw in the same list. Inline-only packets stay at version 1. The reader
supports both. The uncompressed packet limit is 64 MiB in both directions.

## Bulk sprites

A frame is a source crop in texels followed by a logical width and height.
An instance is the one-based frame number followed by the destination
position. Both Lua inputs are dense flat arrays. They can be reused as
soon as `sprites` returns, including while the previous drawing is still
on screen. Trim the arrays when the active count shrinks. Give each
array consecutive integer keys starting at 1, without holes or extra
metadata keys. This also applies to layers, shader parameters, area point
lists and chart field lists.

~~~lua
local frames = {
  0, 0, 24, 16, 48, 32,
  24, 0, 24, 16, 12, 8,
}
local items = {1, 10, 25,  2, 80, 40,  2, 150, 60}
local layer = drawing(function(p)
  p:sprites(sheet, frames, items)
end)
~~~

Rust's `Recorder::sprites` takes `SpriteFrame` and `SpriteInstance`
arrays or vectors. Rust indices start at zero. Each instance occupies
12 bytes of command data. The sheet ID and crop definitions are shared.

The Lua reader counts every key, including keys beyond the sequence
boundary. It then reads each row by index, checking every conversion and
clearing the Lua stack once per row. The core validates the frame table
and every placement before the drawing can be used.

Native windows enable `Core::set_compact_sprites(true)`. For a batch of
at least 1,024 placements the painter shares the validated snapshot
with one sprite draw at the same position in paint order. The renderer
uploads a 36-byte instance per placement and uses the identity vertex
shader. Each new submission gets a fresh snapshot. Replaying the same
drawing can reuse the upload.

For the identity vertex shader the painter stops at the first valid crop
whose destination intersects the visible bounds. Those bounds include
the viewport mapped back into canvas space. If none qualifies, the batch needs
no atlas space, paint marker or upload. In a partially visible batch
the vertex shader discards disjoint sprites before rounded clip coverage.
It also checks crops against the current sheet dimensions. A custom
vertex function can move sprites into view, so it bypasses the early
bounds checks and the final clip applies to its output.

The renderer updates the clock for standalone textures used by custom
vertex or fragment shaders. An ordinary image sharing one of these
textures uses the same binding. Unrelated images can keep their uniforms
between frames until the viewport or scale changes.

Small batches keep sharing ordinary image draws with neighbouring
quads. Hosts that consume quads directly keep this behaviour for all
batch sizes by leaving the switch off, its default.

## Persistent sprites

Build the buffer once from the same two flat arrays. This example moves
each sprite vertically with a separate phase and a shared amplitude.
The drawing itself can be reused if the amplitude stays constant.

~~~lua
local sprites = sprite_buffer(frames, items)
local bob = vertex_shader([[
  fn vertex(v: SpriteVertex, p: array<vec4<f32>, 4>) -> SpriteVertex {
    var result = v;
    result.position.y += sin(v.time * 3.0 + f32(v.index)) * p[0].x;
    return result;
  }
]])
local layer = drawing(function(p)
  p:buffer(sheet, sprites, bob, {8})
end)
~~~

Use `env.request_frame_for("game")` in the view while animating. The
shader uses the frame clock in seconds. To pause or advance a simulation
in fixed steps, pass a game clock through the parameters instead.
[Solar Shift](../../../examples/lua/apps/solar-shift/main.lua) passes
five distances, a crop phase and a wrap width. The optional parameter
array supplies up to 16 finite numbers, padded with zeros and grouped
into four WGSL vectors. Omitting the shader keeps the original placement.

[Kui validates the WGSL](../../../crates/kui-core/src/vertex.rs) before
recording. Supply a function named `vertex` with the signature above.
The renderer defines `SpriteVertex` and owns bindings and entry points.
`index` and `frame` are zero-based unsigned integers. `canvas` is the
logical canvas size. The [vertex stage](../../../crates/kui-core/src/gpu/sprites.wgsl)
uses four fields from the result, all `vec2<f32>`.

| Field | Meaning |
| --- | --- |
| `position` | Top left in logical canvas coordinates |
| `size` | Destination dimensions in logical pixels |
| `corner` | Unit quad corner. Change it to rotate or distort the geometry |
| `source` | Top left of the crop in sheet texels, rounded down. Crop dimensions stay fixed |

Crop and size must be valid at every corner. A nonpositive size or a
crop outside the sheet at any corner skips the entire sprite. The renderer
checks all four corners, so keep expensive corner-dependent calculations
out of the crop and size when possible. The fragment stage reads the shared
clip and tint directly from the draw uniform. Sampling is clamped to the
crop's own texels even on a reflected edge at a half-pixel origin.

Rust uses `Arc<SpriteBuffer>`, `VertexShader::new` or `VertexShader::default`,
and `Recorder::buffer`. Buffers are immutable. Rebuild one if placements
change independently on the CPU, or use `p:sprites` for data streamed
every frame. Updating sheet pixels leaves the buffer intact.

The [wgpu renderer](../../../crates/kui-wgpu/src/sprites.rs) packs 36 bytes
per sprite once per buffer per device. A draw uses one 256-byte uniform
slot containing the canvas transform, clip, sheet region and parameters.
Renderers sharing a device reuse the same geometry, which becomes eligible
for retirement after the last CPU reference goes away. Recorded layers also
keep a reference. The web bridge retains the same geometry across hidden
frames and signals retirement to the receiver. A renderer keeps pipelines
for the current frame and up to eight idle ones. Both the native Metal fast
path and D3D11 defer frames with sprite buffers to wgpu.
Hosts without the sprite pipeline should use `p:sprites` for portability.

The packed web frame now carries sprite draws and resource retirements.
Rebuild the WASI app and WebGPU renderer together when upgrading.

## Pixels and ownership

The [runner](../../../crates/kui-runner/src/image.rs) reads through
`kui.fs.try_read` so packaged paths and test doubles work. Use
`kui.images.load(path)` or `kui.images.decode(bytes)` once for a PNG,
JPEG, WebP or GIF. Both return width, height and a binary Lua string of
straight RGBA8 pixels in row order. Animated inputs yield a still image.
The `try_load` and `try_decode` forms return `true, w, h, rgba` or
`false, message, code`.

Register pixels during a view with `env.add_image(w, h, rgba)`. The
integer ID also works in `image { id = id }` and fragment image inputs.
`env.update_image(id, w, h, rgba)` replaces the full pixel buffer under
the same ID. A live drawing resolves it at paint time, including after
promotion from the atlas to a standalone texture. Missing images and crops
outside the current sheet are skipped. `env.remove_image(id)` releases it
early. A VM may change only its own registrations in that session and
releases the remainder on teardown.
Updating pixels inside a component makes that invocation ineligible for
replay. Its next invocation must run to apply any new pixels.

## Measuring the trade-off

Run `cargo xtask canvas-cost` from the repository root.
[The CPU probe](../../../scripts/canvas-cost.rs) alternates fresh Lua
nodes, reused nodes and a canvas for 1,000 and 10,000 moving rectangles.
It checks equal packed instances and times view construction through
instance packing. [The game benchmark](../../../examples/lua/apps/solar-shift/README.md)
adds a real window, sprites, texture changes and frame scheduling. Keep
the two measurements separate.


## Bindings and migration

[Node](../../../packages/kui/README.md#canvas-layers) carries drawings beside
the frame stream. A canvas opcode names a contiguous range of layers.
Window redraws hold native references, so the stream never carries sprite
arrays or WGSL per frame. Node, [C](../../../crates/kui-ffi/include/kui.h)
and [Odin](../../../packages/odin/kui/canvas.odin) use zero-based frame
numbers and flat 32-bit float rows. Lua tables use one-based frames.

C and Odin callers own drawing, buffer and shader handles. Finish a
drawing once before placement. Free its buffer and shader handles after
recording and the drawing handle after its last placement. Each step
retains the references needed by the next. See the
[C surface test](../../../examples/c/tools/surface.c). Hosts consuming
raw quad lists have no sprite side table through the C ABI. Use streamed
sprites there. The built-in wgpu runner and captures support both paths.

Use `kui_vertex_shader_compile` in C or `vertex_shader_compile` in Odin
for compiler diagnostics in guest line numbers. Check the returned
handle before drawing. A null shader selects identity placement.
The C diagnostic is an owned string value released with `kui_value_free`.
Odin copies it into the temporary allocator.

[Canvas lab](../../../examples/node/apps/canvas.tsx) keeps controls and
labels in JSX. Its chart retains the series and updates a cursor layer.
The sketch pad keeps finished strokes and records only the active one.
The particle field changes uniforms on a persistent buffer.

Run `node examples/node/tools/canvas-cost.mjs` after building the release
addon and installing the Node example dependencies. It checks identical
pixels, warms up 30 frames and rotates three views for 300 measured frames.
For a 120-column, seven-colour history strip on Apple M3 Pro, the median
of three CPU p50s was 0.397 ms for reused nodes, 0.205 ms for a new drawing
every frame and 0.007 ms for a cached drawing. This includes encoding,
layout and paint through the display list. GPU work is outside that timer.

## DevTools live history in Rust

The [live performance strip](../../../crates/kui-core/src/runtime/devtools/perf.rs)
records one drawing each frame. Its internal column batch stores each
rectangle's slot, vertical position, height and colour. Paint resolves the
120 equal widths from the current canvas bounds, so the first frame after
a resize uses the new width. The recorded timeline keeps its keyed bars
for selection, dragging, scrolling and accessibility. Both charts share
the phase order, budget line and overflow cap.

On Apple M3 Pro, five rounds alternated the original and migrated release
binaries. Each case warmed up for 240 frames and timed 1,000 more at 2×
scale. These are medians of the five runs' CPU percentiles in microseconds,
from frame construction through layout, display list and instance packing.
GPU execution and presentation are outside the timer.

| Workload | Before p50 | Canvas p50 | Before p95 | Canvas p95 | Nodes before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| 368 × 78 strip, 120 frames × 7 phases | 102.00 | 11.46 | 122.42 | 13.29 | 1,324 → 4 |
| 1280 × 800 frame, Perf docked right | 249.92 | 163.00 | 280.58 | 182.75 | 1,319 → 124 |

The first case rotates the history each frame. The second uses a single
app leaf, the full dock and a deterministic recording clock so faster code
doesn't change the workload. Quad counts stayed at 842 and 1,175 respectively.
Seven before/after GPU captures matched byte for byte across right and
bottom docks at 1×, 1.5× and 2×.

The [probe](../../../crates/kui-core/src/runtime/devtools/perf/history.rs)
includes a test-only row reference for repeating the isolated comparison
and times the current docked frame. The regular test compares the packed
instances during fill, resize and rollover.

```sh
cargo test --locked --release -p kui-core --lib live_history_cost -- --ignored --nocapture
```

## Kit line charts

With `area = true`, [Kit](../../../addons/kit/src/charts.tl) records one
canvas beneath the strokes. Each continuous run contributes one
`pen:area(points, baseline, color, dx, dy)`. The optional offsets
leave room for samples revealed during a slide or a change of y scale.
The baseline is in canvas coordinates after translation. The fill and strokes travel
in the same sliding and gliding containers. Colour tokens resolve in the
view that records the drawing.

The core skips spans on the baseline and cuts the remaining fill into
eight-vertex polygons. It keeps vertical steps intact and snaps shared
edges to device pixels where sample spacing permits on an untransformed
canvas. Each internal edge belongs to the polygon on its right. The area
shader antialiases the outside outline, so dense or transformed strips do
not blend twice at a cut. This avoids Lua polygon tables and per-polygon
UI nodes. For two series at 1400 × 500
the 100,000-sample scene fell from 652 nodes to 105 and kept 549 fill
quads. GPU captures of stationary and sliding charts with and without
a readout matched across 27 frames at 1×, 1.5× and 2×.

The plot keeps its pointer handling, optional slider, keyboard stepping
and live readout. A series or sparkline already uses one line per run.
Gridlines and labels have keyed transitions. Bars and histogram bins
have individual tooltips, and selectable bars have keyboard actions.
The waterfall already merges dense spans and its named bars support
dragging and selection. Keep these nodes when the interaction belongs to
a particular mark.

### CPU measurements for the area migration

On Apple M3 Pro, five rounds alternated the polygon and canvas Kit
Lua modules in the same optimized [benchmark](../../../crates/kui-lua/benches/kit.rs)
binary. Each case timed 120 samples of four iterations. The table shows
the median of the five run medians in microseconds. Other builds were
active, so absolute timings varied. Times include the host frame through
display-list emission and exclude GPU work. Hover includes input dispatch
and checks the accessible readout at two positions before timing.

| Two-series chart | Previous | Canvas | Reduction |
| --- | ---: | ---: | ---: |
| 300 samples, publish a new revision | 677.6 | 561.9 | 17% |
| 300 samples, new sliding window sample | 784.0 | 578.4 | 26% |
| 300 samples, move the pointer | 934.2 | 752.3 | 19% |
| 100,000 samples, shift the window | 4,057 | 2,673 | 34% |
| 100,000 samples, move the pointer | 4,580 | 2,814 | 39% |
| Between samples, replay the component | 27.05 | 21.36 | 21% |
| Between samples, reuse the tree | 17.32 | 14.34 | 17% |

Run from the repository root. Set `KUI_CHART_KIT` to an absolute path
to an earlier copy of `addons/kit/lua` to measure that revision.

```sh
cargo bench --locked -p kui-lua --bench kit -- line_chart --sample-count 120 --sample-size 4
```

### Hover over stationary series

The chart uses the core's existing `memo` replay for the canvas and
line runs. On a hit it skips the pixel buckets, point tables, clipping
and drawing construction. The dependency list includes channel identity
and revision, series definitions, visible bounds, plot size and slide
geometry. No sample array enters the key. A deferred Lua renderer now
runs with the frame in scope so the memo tracks the colour tokens
resolved while recording a drawing.

Separate memos replay the x ticks and their label rows. The labels
depend on their text and measured widths. The crosshair, readout and
keyboard navigation still use the current sample. Slide and glide
transforms stay on the parents. The core still lays out the chart and
emits the display list each frame.

The comparison below starts with the canvas version above. Ten rounds
alternated the two Kit directories using the same optimized host on an
Apple M3 Pro. Each figure is the median of ten run medians, in ms per
CPU frame, at 1400 × 500 and 1× scale. Both series have the stated row
count, with the first filled. Each run used 120 samples of four frames.

| Workload | Canvas | Cached |
| --- | ---: | ---: |
| Move the pointer, 300 samples | 0.652 | 0.239 |
| Move the pointer, 100,000 samples | 2.371 | 0.434 |
| Shift the window, 100,000 samples | 2.324 | 2.618 |
| Publish a new revision, 300 samples | 0.570 | 0.626 |
| New sliding window sample, 300 samples | 0.574 | 0.663 |

Absolute times rose in the second half of the run. Comparing each round
with its own baseline gives a median increase of 1.6% when shifting the
100,000-sample window, 2.4% when publishing a revision and 2.3% on a
new sliding sample. The cache helps when geometry stays in place.

A separate release build timed each 100,000-sample hover frame individually
with `Instant`, using the same steps as `line_chart_hover`. Five rounds of
1,000 frames per version gave these pooled CPU times in ms.

| Version | Median | p95 | p99 | Maximum | Under 1 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Canvas | 2.166 | 2.868 | 3.358 | 10.816 | 0 / 5,000 |
| Cached | 0.386 | 0.799 | 1.032 | 2.440 | 4,934 / 5,000 |

These are warm hover measurements through display-list emission. They
exclude GPU execution and presentation. Changing the window or publishing
a revision rebuilds the series. All 27 GPU captures in the visual check
matched the uncached version pixel for pixel.

### Native series geometry for moving windows

A pan changes the series memo's bounds. On a miss, Kit now uses
[`SeriesWindow`](../../../crates/kui-core/src/channel/series.rs) to share
one projection across the numeric columns of a channel revision. A
window retains its revision. Each run owns the projected points, so a
script can drop the window and still reuse the run.

```lua
local plot = series_window(ch, {
    x = "time", from = first, to = last_exclusive,
    x_min = left, x_max = right, y_min = low, y_max = high,
    width = width, height = height,
})
local runs = plot:runs("temperature")
local fill = drawing(function(p)
    for _, run in ipairs(runs) do p:area(run, height, 0x4588ee33) end
end)
local strokes = {}
for i, run in ipairs(runs) do
    strokes[i] = line { points = run, width = 1.5, color = 0x4588eeff }
end
```

Rows are zero-based and the end is exclusive. The x column must be
sorted. As in the earlier Lua implementation, a bucket covers roughly
two logical pixels. Buckets start at multiples of their row count,
including a neighbour to the left when needed, with any partial bucket
at the end handled separately. Each keeps its first, least, greatest
and last samples in row order, once per row. Each retained point uses the
x value at its own row. This preserves peaks across irregular sample gaps.
The cache moves those values with the corresponding y buckets and reads
new values directly from channel chunks. Appending a revision does not
require copying the full x column. A fully missing bucket breaks the line.
Each run has at least two points. A plot width of overscan on each side
allows a slide under the clip. A jump greater than the window span
displays the new window immediately. Smaller subsequent steps resume
sliding. Projection and clipping use double
precision until the final conversion to local pixel coordinates.

The host still chooses the axes, the y range and the nearest sample for
the readout. A stroke borrows the native points during node construction.
The fill takes a copy, applying its optional horizontal offset. Neither
path builds a Lua table per point.

#### Moving-window measurements

Six paired rounds alternated the old and new Kit Lua directories with
the same optimized host on Apple M3 Pro. Both versions include the
stationary memo. Times are the median of six run medians in ms per CPU
frame. Each run used 120 samples of four frames at 1400 × 500 and 1×
scale, with two series and the first filled. The host builds the view,
lays it out and emits the display list. GPU execution and presentation
are excluded.

| Workload | Lua projection | Native projection |
| --- | ---: | ---: |
| Change the left edge, 100,000 samples | 1.918 | 0.657 |
| Pan both edges, 100,000 visible samples | 1.885 | 0.662 |
| Publish a new revision, 300 samples | 0.494 | 0.263 |
| New sliding window sample, 300 samples | 0.521 | 0.298 |
| Hover over stationary data, 100,000 samples | 0.357 | 0.368 |

The existing `line_chart_100k` alternates the window width by one sample
with the last row fixed. `line_chart_pan_100k` moves both bounds forward
one row per frame through 120,000 rows. Both reuse an immutable channel.
The 300-sample publication case includes replacing data.

A separate release run used `Instant` around each individual frame in
the same loops. Each version ran ten rounds of 1,000 frames per case.
These are pooled CPU times in ms.

| Workload | Projection | Median | p95 | p99 | Under 1 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Change left edge | Lua | 1.889 | 2.350 | 2.843 | 0 / 10,000 |
| Change left edge | Native | 0.665 | 0.912 | 1.325 | 9,664 / 10,000 |
| Pan both edges | Lua | 2.010 | 3.314 | 4.154 | 0 / 10,000 |
| Pan both edges | Native | 0.695 | 1.213 | 1.487 | 9,115 / 10,000 |

All 36 before-and-after GPU captures matched pixel for pixel, including
100,000-sample pans at 1×, 1.5× and 2×. Use the command above to run
the full line chart suite or filter to the two moving windows.

```sh
cargo bench --locked -p kui-lua --bench kit -- line_chart_100k line_chart_pan_100k --sample-count 120 --sample-size 4
```

### Reusing buckets across pans

[Kit line charts](../../../addons/kit/src/charts.tl) keep one
[`SeriesCache`](../../../crates/kui-core/src/channel/series.rs) per chart
instance. The cache holds the previous plot's reductions and a scratch
buffer. It retains no channel or frame history. A weak key ties it to the
chart's lifetime and keeps native data out of saved UI state.

Integer timestamps are rebased before conversion to floating point, so
adjacent nanoseconds stay distinct even at large absolute values. The
binding passes integer x bounds through as integers. Hover searches use
the same relative coordinates as the drawing. At integer epochs where
a double cannot represent a fractional tick, the trailing window starts
at the first whole timestamp inside the requested interval. When the old and new
vertical ranges do not overlap, the chart adopts the new scale immediately
so the series stays visible. Identical requests reuse the prepared extents
as well as the geometry.

A complete bucket can be reused when the channel identity, revision,
column and number of rows per bucket match. Each bucket keeps its
extrema and their timestamps together. The intersecting range
stays in place for a small pan or moves within the same allocation when
the pan crosses a bucket boundary. Newly exposed full buckets and the
partial tail are reduced from the source. The cache splits the buckets
that cross the viewport edges for both drawing and scaling. An offscreen
outlier cannot displace a visible peak in the same bucket. The unsplit
buckets remain available for reuse during the next pan. Rows drawn outside
the visible range for clipping and slide animation cannot change the
scale or become keyboard selections. A range falling
entirely between two samples uses their endpoints for the scale without
exposing either sample as a selection.

Use `series_window` for a single projection. For a moving plot, keep
the cache across calls to `update`. The visible row interval is zero-based
and excludes `to`. The indices passed to `runs` are one-based positions
in `fields`. Optional `drawn_from` and `drawn_to` extend the interval
for interpolation. Rust takes separate visible and drawn ranges. A failed
update invalidates the cache's prepared runs. Runs already returned to
the caller remain valid.

```lua
local cache = series_cache()

local function pan(ch, first, stop, left, right, width, height)
    local lo, hi = cache:update(ch, {
        x = "time", fields = { "a", "b" }, width = width,
        from = first, to = stop, drawn_from = math.max(0, first - 1),
    })
    if lo ~= lo then return {}, {} end
    if lo == hi then lo, hi = lo - 1, hi + 1 end
    local axes = {
        x_min = left, x_max = right, y_min = lo, y_max = hi, height = height,
    }
    return cache:runs(1, axes), cache:runs(2, axes)
end
```

#### Panning latency

Ten rounds alternated the previous native projection and the cache in
one optimized benchmark binary on Apple M3 Pro. Each round recorded
1,000 individual CPU frames per version and workload, after warmup.
Each chart had two 100,000-sample series, the first filled, at 1400 × 500
and 1× scale. The pan advanced one row at a time over 120,000 rows. The
other case changed just the left edge. Timings in ms include building
the view, layout and display-list emission, excluding GPU execution and
presentation. Percentiles use the pooled frames and nearest rank.

| Workload | Reduction | Median | p95 | p99 | Maximum | Under 1 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Pan both edges | Fresh | 0.619 | 0.694 | 0.733 | 1.264 | 9,998 / 10,000 |
| Pan both edges | Reused | 0.319 | 0.413 | 0.471 | 3.696 | 9,968 / 10,000 |
| Change left edge | Fresh | 0.616 | 0.705 | 0.768 | 0.999 | 10,000 / 10,000 |
| Change left edge | Reused | 0.311 | 0.401 | 0.422 | 0.740 | 10,000 / 10,000 |

The cached pan's p95 ranged from 0.401 to 0.851 ms across rounds. All 32
frames over 1 ms occurred in one round. The fresh baseline also came in
under 1 ms at p95 in this run. Compare implementations within a paired
run because machine load and timing harnesses vary. A separate six-round
check with 120 samples of four frames each put median pan time at 0.623
vs 0.332 ms and stationary hover at 0.346 vs 0.238 ms. Publishing a new
300-row revision was effectively unchanged at 0.246 vs 0.245 ms. All 36
GPU captures matched the previous projection byte for byte.

Repeating the pan with the previous standalone release timing loop for
10,000 frames per version gave 0.707 ms p95 fresh and 0.408 ms cached.
All 10,000 cached frames in that check finished under 1 ms.

For a comparison from a clean checkout, repeat the command below with
`KUI_CHART_FRESH=1`. This benchmark-only mode creates a new native cache
for each update, including allocation costs. It measures the current
algorithm with reuse disabled. The historical fresh numbers above used
an earlier projection implementation. Set `KUI_CHART_KIT` to a saved
Kit Lua directory to time another revision.
The optional frame log appends rows containing the case and duration in
nanoseconds. File writes happen after timing. Use a fresh path per run.

```sh
KUI_CHART_FRAME_CSV=frames.csv cargo bench --locked -p kui-lua --bench kit -- \
  line_chart_100k line_chart_pan_100k --sample-count 1000 --sample-size 1
```

## Review benchmarks

These paired runs on an Apple M3 Pro compare the canvas implementation
saved before review with the fixes on the same machine. Both builds
already had persistent buffers and cached reductions. The base commit
alone cannot run these workloads. The two builds alternated run order across rounds.

### Uncapped Solar Shift

The [sprite benchmark](../../../examples/lua/apps/solar-shift/README.md)
renders animated PNG crops into a 1920 × 1200 Metal target. The HUD,
Lua simulation and exhaust texture updates run with vsync and presentation
out of the loop. The benchmark checks that bulk and persistent rendering
agree at tick 60. Each build ran three rounds of 240 measured frames per
case. FPS is the median of three uninstrumented throughput runs. GPU
numbers pool 720 main-pass timestamp pairs from separate runs per case.

| Sprites | Submission | FPS before → after | GPU p50 before → after (ms) | GPU p95 before → after (ms) |
| ---: | --- | ---: | ---: | ---: |
| 50,000 | Bulk | 236.7 → 237.1 | 3.082 → 2.922 | 4.489 → 4.059 |
| 50,000 | Persistent | 433.4 → 572.0 | 2.050 → 1.543 | 3.207 → 2.630 |
| 100,000 | Bulk | 115.5 → 115.8 | 5.581 → 5.448 | 7.077 → 6.977 |
| 100,000 | Persistent | 243.4 → 333.9 | 3.927 → 2.688 | 5.246 → 3.827 |

The persistent sprite fragment shader reads the shared clip and tint from
the draw uniform. This avoids interpolating identical values across every
sprite and leaves per-sprite crop validation in place.

### CPU recording and history

Each entry is the median of three paired runs in microseconds, with each
run contributing its own p50 and p95. The Node probe draws 120 columns
of seven phases and checks the pixels against the node representation.
The Lua probe includes instance packing for 10,000 moving rectangles.
The Rust history probe measures the live strip and the full docked view.

| Workload | p50 before → after (µs) | p95 before → after (µs) |
| --- | ---: | ---: |
| Rust history strip | 12.17 → 12.12 | 12.42 → 12.54 |
| Rust docked DevTools | 171.17 → 170.42 | 189.79 → 188.42 |
| Node recording each frame | 199 → 200 | 222 → 221 |
| Node cached layer | 7 → 7 | 10 → 9 |
| Lua individual rectangles | 980 → 1,061 | 1,046 → 1,141 |

The Lua per-command case regressed by 81 µs at the median. Recording
now tracks argument errors even when the script catches them. The
same workload with reused Lua nodes took 10,705 µs after the changes.
The bulk sprite comparison above measures a separate submission path.

### Individual Lua rectangles after tuning

The follow-up compared the validated build above against a change to
Lua argument conversion alone. The five- and six-argument `p:rect`
forms use checked Lua stack reads. If a conversion fails, mlua decodes
the original arguments for its normal optional values and diagnostics.
The core recorder still checks geometry, radius and the operation limit.

On the same M3 Pro, six pairs alternated which release binary ran first.
The [original probe](https://github.com/qxuken/kui/blob/af8eca28bc6b05c6aaf828d16a21236fea81ec53/scripts/canvas-cost.rs)
warmed up for 20 frames per run, then measured 100 frames with 10,000
separate calls per frame. It checked the packed output against fresh and
reused nodes outside the timer on each frame.
Times include Lua, layout, paint and GPU instance packing, excluding GPU
execution. The last row takes the median of each column.

| Pair | Before p50 (µs) | After p50 (µs) | Before p95 (µs) | After p95 (µs) |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 1,075 | 854 | 1,460 | 1,014 |
| 2 | 1,075 | 853 | 1,164 | 961 |
| 3 | 1,077 | 861 | 1,138 | 941 |
| 4 | 1,100 | 870 | 1,321 | 940 |
| 5 | 1,056 | 849 | 1,151 | 928 |
| 6 | 1,001 | 835 | 1,052 | 917 |
| Median | 1,075 | 853.5 | 1,157.5 | 940.5 |

The final build also validates layer lists, sparse sprite rows and
parameters, empty buffers and short area fills. Six more paired runs
against the same saved pre-tuning binary gave the following results.

| Pair | Before p50 (µs) | Final p50 (µs) | Before p95 (µs) | Final p95 (µs) |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 990 | 798 | 1,097 | 887 |
| 2 | 1,018 | 873 | 1,088 | 1,410 |
| 3 | 1,054 | 794 | 1,154 | 865 |
| 4 | 1,011 | 788 | 1,092 | 858 |
| 5 | 1,001 | 807 | 1,101 | 875 |
| 6 | 995 | 790 | 1,068 | 846 |
| Median | 1,006 | 796 | 1,094.5 | 870 |

The median fell by 21%. All six run medians and five of six p95 values
were below 1 ms. Other builds were active during part of this comparison,
including the second pair. All samples are included. The 1,000-rectangle
case fell from 105.5 to 83.5 µs at the median.

### Cost of checking streamed sprite arrays

Six paired runs repeated the uncapped Solar Shift workload with the
saved optimized shader build and the final Lua validation changes.
Each median FPS value uses all six runs. GPU p50 and p95 pool 1,440
timestamp pairs for each build and case.

| Sprites | Submission | FPS before → final | GPU p50 before → final (ms) | GPU p95 before → final (ms) |
| ---: | --- | ---: | ---: | ---: |
| 50,000 | Bulk | 226.2 → 197.6 | 2.935 → 2.890 | 4.193 → 4.088 |
| 50,000 | Persistent | 546.0 → 558.8 | 1.541 → 1.540 | 2.676 → 2.144 |
| 100,000 | Bulk | 114.8 → 88.7 | 5.404 → 5.406 | 6.805 → 6.781 |
| 100,000 | Persistent | 319.0 → 330.6 | 2.694 → 2.684 | 4.026 → 3.849 |

The streamed path checks for extra table keys on every submission.
This catches sparse tails that a sequence read would silently omit.
At 100,000 sprites the placement table contains 300,000 keys. During
this comparison other builds were intermittently active. Bulk throughput
at 100,000 varied from 100.7 to 118.6 FPS before and from 37.2 to
100.1 FPS after, so the observed difference includes scheduling noise.
Persistent buffers check the large arrays only when created. Prefer them
for large scenes that can animate from a clock and per-draw parameters.

### Compact streamed sprites

Five pairs compared the validated quad path above with compact submission
and row-wise Lua reads. Both builds checked all keys, values, frame indices
and geometry. Both ran the same Solar Shift script on Apple M3 Pro, Metal,
1920 × 1200 offscreen, without vsync. Each run used 60 warm-up frames,
240 throughput frames and a separate pass with GPU timestamps. The
benchmark checks matching pixels at tick 60. It also checks that consecutive
streamed frames change placements and only persistent mode reuses geometry.

The release binaries were built first and run in alternating order with
`KUI_RUNS=1`. A process monitor sampled every 200 ms and saw no concurrent
builds during the ten runs. FPS is the median of five runs per build. GPU
percentiles pool 1,200 render-pass samples per build and case. The GPU
timestamps exclude CPU work and uploads, which throughput includes.

| Sprites | Submission | FPS before → after | GPU p50 before → after (ms) | GPU p95 before → after (ms) |
| ---: | --- | ---: | ---: | ---: |
| 50,000 | Streamed | 201.5 → 256.7 | 2.917 → 1.542 | 3.959 → 1.870 |
| 50,000 | Persistent | 557.9 → 583.7 | 1.551 → 1.540 | 2.272 → 2.015 |
| 100,000 | Streamed | 100.5 → 130.1 | 5.456 → 2.690 | 6.728 → 3.254 |
| 100,000 | Persistent | 331.7 → 332.1 | 2.699 → 2.687 | 3.940 → 3.296 |

| Pair | 50k streamed before → after (FPS) | 100k streamed before → after (FPS) |
| ---: | ---: | ---: |
| 1 | 189.1 → 250.4 | 101.6 → 132.3 |
| 2 | 201.5 → 259.2 | 98.8 → 126.8 |
| 3 | 190.5 → 254.5 | 99.2 → 127.4 |
| 4 | 202.4 → 256.7 | 100.5 → 130.1 |
| 5 | 204.1 → 262.1 | 102.1 → 131.1 |

At 100,000 streamed sprites, throughput increased 29.4% and the mean
interval between completed frames at median throughput fell from 9.95
to 7.69 ms. Every run exceeded 115 FPS. This measures sustained offscreen
throughput. Presentation, input and per-sprite collisions are outside
the benchmark.

### Mixed textures and clipped sprites

On an Apple M3 Pro using Metal, four pairs compared the previous compact
renderer with the visibility and texture clock changes. Both builds ran
the same timed workloads. The baseline used a copy with those renderer
changes reversed. The updated benchmark also checks the distinct texture
count and compact batch size before timing. Both versions compare pixels
against the ordinary image path for the Rust cases and against the other
submission mode for the Lua game.

The [sprite benchmark](../../../crates/kui-runner/benches/sprites.rs) ran
with `KUI_RUNS=1` per process, alternating which binary went first.
A process monitor checked for overlapping builds about every 180 ms.
Interrupted runs were discarded and repeated. Each scene starts fresh,
warms up for 60 frames and renders 240 frames offscreen at 1920 × 1200
without vsync. FPS is median completed throughput across four runs,
including CPU work, uploads and the final GPU wait. The GPU columns
pool 960 render-pass timestamp intervals from separate instrumented
runs. Those intervals can overlap across frames and are not additive
with the throughput timings.

| Scene | Sprites | FPS before → after | GPU p50 (ms) | GPU p95 (ms) |
| --- | ---: | ---: | ---: | ---: |
| 100 textures | 1,024 | 945.9 → 1,485.4 | 0.249 → 0.118 | 0.455 → 0.138 |
| 1,000 textures | 1,024 | 143.2 → 778.9 | 0.454 → 0.452 | 0.598 → 1.307 |
| 99% clipped | 100,000 | 441.6 → 1,704.2 | 6.365 → 0.550 | 9.279 → 0.739 |
| 100% clipped | 100,000 | 447.1 → 3,000.4 | 5.767 → 0.057 | 8.975 → 0.381 |
| Lua streamed | 50,000 | 234.1 → 237.0 | 2.170 → 2.001 | 2.982 → 2.779 |
| Lua persistent | 50,000 | 584.6 → 643.6 | 1.540 → 4.762 | 2.096 → 7.127 |
| Lua streamed | 100,000 | 117.8 → 117.3 | 3.968 → 4.021 | 5.874 → 5.912 |
| Lua persistent | 100,000 | 341.8 → 381.0 | 2.683 → 7.652 | 3.656 → 11.495 |

Both mixed scenes draw 1,024 animated PNG crops plus 1,000 image nodes.
Each node samples a 1 × 1 standalone texture. Only the number of distinct
textures changes, so this tests binding and uniform updates with minimal
texture bandwidth. The clipped scenes still
generate and validate 100,000 placements each frame in Rust. Hidden
sprites lie outside the canvas but inside the render target. The Lua
game streamed 100,000 sprites at 130.2, 120.9, 113.7, 101.0 FPS in run order.

Other tests and background workloads were active during some runs.
Two of the four streamed runs at 100,000 cleared 115 FPS. The 0.4%
median difference is small compared with the spread between runs.
Persistent throughput rose while render-pass timestamp intervals grew
substantially. These intervals measure elapsed time on the GPU timeline
during instrumented runs. They do not isolate the cost of shader work.
The [isolated runs](#persistent-sprite-pass-latency) below explain the increase.

The same four-pair procedure measured Kit frame times on two 100,000-sample
series per chart, with 1,000 frames per case and run. These measurements
include the chart view, layout and emission. The first set preceded the
optional hover callback cache. Both sets run with that callback disabled.

| Chart CPU p95 (ms) | First set, before → after | Repeat under load, before → after |
| --- | ---: | ---: |
| Pan by one row | 0.416 → 0.426 | 3.181 → 1.414 |
| Move one window edge | 0.419 → 0.420 | 2.079 → 2.135 |

The repeat coincided with heavy test activity in other workspaces.
Frame times include scheduling delays. Only the first set met the
1 ms p95 target for both cases.

A separate stationary chart test moves the pointer with host `on_hover`
notifications enabled. It uses the same binary on both sides, switching
only the Kit Lua source to isolate caching the three-pixel hover targets.
The median of four run medians fell from 10.445 to 1.031 ms. The
pointer readout remains live. Changes to the series, window, dimensions
or animation offset remap the targets.

```sh
cargo bench --locked -p kui-lua --bench kit -- line_chart_callback_100k --sample-count 200 --sample-size 1
```

### Persistent sprite pass latency

The longer timestamp intervals above came from **overlapping passes**.
The previous renderer wrote the clock to every standalone texture's
uniform buffer whenever any sprite shader ran. In Solar Shift this meant
updating the exhaust image's uniform on every frame. The animated sprite
sheet reads the atlas clock independently. Removing the redundant write
let Metal overlap consecutive passes in this scene.

We reran the [benchmark](../../../crates/kui-runner/benches/sprites.rs)
on the same M3 Pro with the same previous and current renderers, selecting
only the persistent Lua game. All binaries were built in advance. A process
monitor checked for host builds and tests during each run and checked
Docker activity around the runs. No concurrent builds or tests were
detected. Each process ran 60 warmup and 240 measured frames per sample
at 1920 × 1200 offscreen without vsync. We alternated build order across
four pairs at 100k and three pairs at 50k. Rates are medians of whole
runs. Percentiles pool GPU pass timestamps across runs.

| Sprites | Submission | FPS before → after | FPS with queries | Pass p50 (ms) | Pass p95 (ms) | Overlapping adjacent pairs |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 100,000 | Pipelined | 329.4 → 382.9 | 339.4 → 393.2 | 2.686 → 7.814 | 3.603 → 11.352 | 0 → 800 of 956 |
| 100,000 | Serial | 296.0 → 305.2 | 299.5 → 299.0 | 2.685 → 2.689 | 3.473 → 3.449 | 0 → 0 of 956 |
| 50,000 | Pipelined | 574.8 → 656.1 | 576.9 → 655.2 | 1.543 → 4.770 | 2.433 → 7.482 | 0 → 600 of 717 |
| 50,000 | Serial | 478.0 → 488.1 | 479.0 → 487.6 | 1.540 → 1.541 | 2.060 → 2.105 | 0 → 0 of 717 |

In three control runs at 100k we kept the previous shader and renderer
and set just the standalone texture clock to zero for this scene. This
reproduced the change with 381.6 FPS, 7.871 ms median pass latency and
600 of 717 adjacent passes overlapping. Shaders that use a standalone
texture's clock still need updates in production.

At 100k the current renderer completed one frame every 2.61 ms on average
at median throughput. In each instrumented run the timestamps showed 40
groups of six passes. Within each group the next pass began before the
preceding pass ended. The boundaries match the [six mapped frame slots](../../../crates/kui-wgpu/src/lib.rs)
and the wait when all slots are occupied. Individual passes really did
span more time. Summing their durations would count overlapping time
multiple times.

Use `KUI_SPRITE_CASE=100000/gpu` and repeat with `KUI_SPRITE_SERIAL=1`
to [compare the two modes](../../../examples/lua/apps/solar-shift/README.md#local-measurements-on-apple-m3-pro-metal).
Serial mode waits after every submission. Its pass times show no material
increase in isolated render cost. Keep pipelining enabled for throughput.
Neither measurement includes presentation or input-to-display latency.

### Moving and stationary charts

Five paired rounds recorded 1,000 CPU frames each per moving case and
build. Each chart draws two series of 100,000 visible samples at
1400 × 500 with an area under the first series. The timings include view
construction, layout and display-list emission. They exclude GPU work
and presentation. Each row pools 5,000 frames. The fresh variant creates
a new cache every update with `KUI_CHART_FRESH=1`.

| Window | Build | Median (ms) | p95 (ms) | p99 (ms) | Maximum (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| Pan | Before review | 0.331 | 0.452 | 0.549 | 1.047 |
| Pan | After review | 0.334 | 0.423 | 0.479 | 0.788 |
| Pan | After review, fresh | 0.493 | 0.588 | 0.673 | 2.190 |
| Left edge | Before review | 0.321 | 0.443 | 0.580 | 1.333 |
| Left edge | After review | 0.328 | 0.430 | 0.478 | 0.875 |
| Left edge | After review, fresh | 0.490 | 0.596 | 0.679 | 1.695 |

All 10,000 cached frames after review came in under 1 ms in this run.
Median costs rose by 3–6 µs while p95 fell in both cases. Stationary
hover fell from 252.5 to 246.1 µs, taking the median of five run
medians with 120 samples of four frames each. These results describe
this workload and machine. A one-row pan keeps most reduction buckets
reusable. New channel revisions require new reductions.
