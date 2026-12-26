# Solar Shift

Click the playfield to launch. Move the pointer up and down to catch
crystals and avoid red mines. Click to pause, resume or retry after a hit.

From the repository root, build and run the local CLI.

```sh
cargo build --locked --release -p kui-cli
target/release/kui run examples/lua/apps/solar-shift --size 960x600
target/release/kui test examples/lua/apps/solar-shift
```

[The game](main.lua) uses one [canvas](../../../../docs/adr/drafts/a-canvas-records-drawings.md)
between two ordinary rows. It records the landscape on resize, rebuilds
the actors in paint order and streams the engine flame to a 14 × 5 RGBA
image at 22 Hz. The ship, crystals and mines use crops from one
[PNG sheet](sprites.png). The game stops requesting frames while paused.

During play, `kui.next_frame` samples the clock, playfield size and pointer
before painting. It calls [`update`](../../../../docs/adr/0064-the-kui-runner.md)
with a tick so the ship, collisions and score all use the same input.
The portable benchmark host only calls `view`, so it runs the same callback
at entry. Repeated layouts at the same timestamp never advance the game twice.

## GPU time and uncapped throughput

Run the [GPU benchmark](../../../../crates/kui-runner/benches/sprites.rs)
from the repository root on an adapter with timestamp queries.

```sh
cargo bench --locked -p kui-runner --bench sprites
```

The `bulk` and `gpu` cases drive the Lua game, including the HUD, changing sprite crops and
exhaust texture, at a fixed simulation step of 1/120 second. Kui draws into a
1920 × 1200 BGRA texture (960 × 600 at 2×). There is no window, presentation
queue, input loop or vsync. Each run checks the pixels at tick 60 against
the first run, then measures ticks 61–300. Both modes draw the same 12 × 8
sprites from one PNG. The extra sprites have no collision simulation.

Four Rust scenes isolate renderer costs using the same animated PNG crops.
Each streams fresh placements every frame. The benchmark compares their
pixels with ordinary image quads at tick 60, outside the timing interval.

| Case | Sprites | Workload |
| --- | ---: | --- |
| `mixed100` | 1,024 | 1,000 image draws cycling through 100 standalone textures |
| `mixed1000` | 1,024 | The same draws with 1,000 distinct standalone textures |
| `hidden99` | 100,000 | 1,000 sprites inside the canvas clip |
| `hidden100` | 100,000 | Every sprite outside the canvas clip |

The hidden sprites still lie inside the render target. The 400 × 400
logical canvas clips them. The mixed cases promote 1 × 1 images with
`update_image` once at setup so texture updates stay out of the timing.

Each of three rounds runs the modes in alternating order. Each case runs
twice with a fresh scene.

1. Throughput includes scene construction, Lua for the game, layout,
   uploads, encoding, submission and a
   final wait for the GPU. The CPU and GPU can overlap between frames.
   FPS is completed frames divided by wall time, with no queries active.
2. GPU pass latency uses the main render pass's beginning and end timestamps.
   The pass includes the clear, game and UI. CPU preparation and preceding
   uploads are outside it. The benchmark resolves all 480 timestamps in one
   readback after the run and converts ticks using the queue period.
   Passes from different frames can overlap. The benchmark reports how
   many adjacent passes overlap and the FPS with timestamps enabled.

### Local measurements on Apple M3 Pro, Metal

In the [isolated GPU comparison](../../../../docs/adr/drafts/a-canvas-records-drawings.md#persistent-sprite-pass-latency)
100k persistent sprites reached 382.9 FPS. When frames overlapped, a pass
spanned 7.814 ms at the median. Waiting after every submission brought
that to 2.689 ms and reduced throughput to 305.2 FPS.

The [mixed texture and clipping benchmarks](../../../../docs/adr/drafts/a-canvas-records-drawings.md#mixed-textures-and-clipped-sprites)
include four more runs of this game with the latest visibility changes.
At 100k sprites the median was 117.3 FPS streamed and 381.0 FPS persistent.
The streamed runs ranged from 101.0 to 130.2 FPS.

In [five earlier paired runs](../../../../docs/adr/drafts/a-canvas-records-drawings.md#compact-streamed-sprites)
the validated `bulk` path reached 256.7 FPS at 50k and 130.1 FPS at 100k.
The 100k runs ranged from 126.8 to 132.3 FPS. Lua still updates all
placements each tick. The renderer now uploads them as compact instances.

The earlier three-round results below isolate the shader optimization.
They predate dense Lua array validation and compact streaming.

| Sprites | Mode | GPU p50 | GPU p95 | Completed FPS by round | Median FPS | ms/frame at median FPS |
| ---: | --- | ---: | ---: | --- | ---: | ---: |
| 50,000 | bulk | 2.922 ms | 4.059 ms | 236.8, 238.4, 237.1 | 237.1 | 4.218 |
| 50,000 | gpu | 1.543 ms | 2.630 ms | 578.2, 572.0, 570.4 | 572.0 | 1.748 |
| 100,000 | bulk | 5.448 ms | 6.977 ms | 115.8, 119.0, 115.3 | 115.8 | 8.634 |
| 100,000 | gpu | 2.688 ms | 3.827 ms | 340.7, 314.6, 333.9 | 333.9 | 2.995 |

The GPU percentiles pool 720 samples per row. Persistent buffers increased
throughput 2.41× at 50k and 2.88× at 100k. These measurements used three
paired runs against the [pre-review build](../../../../docs/adr/drafts/a-canvas-records-drawings.md#review-benchmarks)
with one round per process.
In those earlier measurements the GPU pass accounted for most of the time
between completed frames with persistent geometry. Larger sprites, more overlapping
translucent pixels and independent simulation work change these numbers.

Set `KUI_RUNS` to change the round count or `KUI_SPRITE_RESULTS` to choose
a directory. The default `target/sprite-gpu/uncapped.csv` gives each
pass's start relative to the first pass (`gpu_start_ms`) and elapsed
time (`gpu_ms`). Both `run_fps` (queries off) and `timed_fps` (queries on)
are whole-run rates. Divide 1,000 by FPS for the average interval between
completed frames.

To isolate one case, set `KUI_SPRITE_CASE` to the count and mode.
Run the full suite for the pixel comparison between bulk and GPU modes.
With `KUI_SPRITE_SERIAL=1` both samples wait for GPU completion after
each submission. This removes overlap between frames and includes a
CPU wait in the FPS figures. Use it to compare pass latency.

```sh
KUI_SPRITE_CASE=100000/gpu KUI_SPRITE_RESULTS=target/pipelined \
  cargo bench --locked -p kui-runner --bench sprites
KUI_SPRITE_CASE=100000/gpu KUI_SPRITE_RESULTS=target/serial KUI_SPRITE_SERIAL=1 \
  cargo bench --locked -p kui-runner --bench sprites
```

## Windowed sprite benchmark

After building the release CLI, run the [benchmark](../../../../scripts/sprite-cost.py)
from the repository root. Keep the window visible. Python 3 uses only its
standard library.

```sh
python3 scripts/sprite-cost.py
```

The script checks that both modes produce byte-identical PNGs at ticks
1 and 137 for each sprite count. It then alternates the order of the
windowed runs and saves captures, raw traces and `summary.json` in
`target/sprite-gpu/`. Use `--counts 1000 10000 --runs 1` for a shorter check.

For one run, pass the sprite count (0 to 100,000), number of ticks and
submission mode after `--bench`. Use `--pose 100000 137 gpu` to hold tick
137 for a screenshot.

```sh
KUI_PERF_TRACE=target/gpu.kuitrace target/release/kui run examples/lua/apps/solar-shift \
  --no-rename --size 960x600 -- --bench 100000 360 gpu
target/release/kui perf summary target/gpu.kuitrace --frames 61:350
```

Each tick advances the game by 1/120 second. The ship steers itself and
survives contact with mines. All sprite modes include the UI, gameplay
and streaming exhaust texture. The extra swarm moves 12 × 8 sprites at
five speeds and cycles through three crops of the same PNG. The swarm
has no per-sprite collision simulation.

- `single` sends one `p:sprite` call per sprite.
- `bulk` (the default) computes positions and frames in Lua, fills a
  reusable array and calls `p:sprites` once per tick.
- `gpu` uploads a [sprite buffer](../../../../docs/adr/drafts/a-canvas-records-drawings.md#persistent-sprites)
  when the scene starts or resizes. Lua sends seven numbers per tick.
  The vertex shader moves each sprite and chooses its crop.

### Local measurements

Release build on Apple M3 Pro, macOS, 120 Hz, 960 × 600 logical pixels
at 2× scale. Each row pools frames 61–350 from three runs. This excludes
initial upload and shader compilation. The final column counts frames
with more than 8.33 ms of CPU and driver work.

| PNG sprites | Mode | Work p50 | Work p95 | Mean frame-start interval | Over 120 Hz budget |
| ---: | --- | ---: | ---: | ---: | ---: |
| 50,000 | bulk | 5.654 ms | 5.868 ms | 8.33 ms | 0 / 870 |
| 50,000 | gpu | 0.407 ms | 0.461 ms | 8.33 ms | 0 / 870 |
| 100,000 | bulk | 11.010 ms | 11.421 ms | 12.50 ms | 870 / 870 |
| 100,000 | gpu | 0.417 ms | 0.459 ms | 8.33 ms | 0 / 870 |

Median CPU and driver work fell by a factor of 13.9 at 50,000 sprites
and 26.4 at 100,000. Both modes kept up with 120 frame starts per second
at 50,000. At 100,000 the rate rose from about 80 to 120. The trace
does not measure GPU completion or physical presentation. Larger sprites,
more sheets, more overdraw or independent CPU simulation can change the
result.

## Earlier rectangle baseline

The optional `stars` mode retains the original rectangle workload.
The following memory and CPU measurements predate bulk sprites.

For a separate memory check on macOS, run the following without tracing.

```sh
/usr/bin/time -l target/release/kui run examples/lua/apps/solar-shift \
  --no-rename --size 960x600 -- --bench 50000 480 stars
```

Peak resident memory was 207 MB. The same workload reached 1,207 MB
before the Lua binding accounted for native drawing buffers during
garbage collection. Both figures include the whole runner process.

### CPU comparison

Run `sh scripts/canvas-cost.sh` from the repository root with Nushell
installed. It checks that all three views produce identical packed
instances each frame. For 10,000 moving rectangles, the median of three
p50 measurements on the same machine was 14.376 ms for fresh nodes,
10.711 ms for reused nodes and 0.986 ms for a canvas. Each run warms
up for 20 frames and times 100 frames per case through instance packing.
This probe excludes the window and GPU.
