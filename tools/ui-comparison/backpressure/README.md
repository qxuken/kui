# GPU completion and drawable acquisition

These exploratory runs use the Kui build from the [previous study](../../../docs/ui-comparison-latency.md)
on the same 120 Hz M3 Pro Mac. They are separate from the quiet comparison.
Some probes overlapped compilation. The observer adds callbacks and logging
on several threads, so its CPU time and memory cannot be substituted for
the measurements in the main suite.

## What happened on a long frame

In [one six-second unchanged-text trace](repeat.csv), 707 callbacks remained
after removing startup. The median delay between submission and display was
32.174 ms. The GPU finished within 0.817 ms of submission at p95, and the
maximum was 1.263 ms. The two presentation gaps over 12.5 ms had different
timelines. Frame indices below start at zero after warmup.

| Frame | Submit interval ms | Worker acquisition ms | Ready to submit ms | Submit to GPU end ms | Submit to display ms | Display interval ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 7 | 8.633 | 8.554 | 0.068 | 0.553 | 40.247 | 16.667 |
| 8 | 8.600 | 8.528 | 0.061 | 0.559 | 39.980 | 8.333 |
| 9 | 16.557 | 16.483 | 0.063 | 0.576 | 31.757 | 8.333 |
| 460 | 22.947 | 8.419 | 14.515 | 0.555 | 25.749 | 16.663 |
| 461 | 1.356 | 0.013 | 1.329 | 0.243 | 32.726 | 8.333 |

Frame 7 finished on the GPU almost 40 ms before Metal reported presentation.
The worker waited an extra refresh for a surface **two submissions later**.
This agrees with the [earlier cross-framework result](../presentation/README.md)
and points to pressure downstream of rendering. Neither trace identifies
the precise reason for the compositor delay.

Frame 460 had a long delay **after the drawable became available** and
before the next submission. Display-link ticks continued at ordinary
intervals. The trace does not separate main-thread scheduling, application
work and time in the driver during that delay. A slow GPU draw cannot
explain either event. The other two unchanged-text baseline launches had
no long presentation gaps.

## Experiments

The [summary](summary.csv) lists the final ten instrumented launches in order.
`timing-0` uses the ordinary acquire worker, and the suffix distinguishes
launches. Each probe ran for six seconds after the harness warmup.

* `mtrace-1` and `mtrace-2` temporarily switched sustained animation to
  CAMetalDisplayLink with preferred frame latency 1 and 2. Its delegate
  provided the drawable directly while the ordinary CADisplayLink was paused.
  Submission p95 tightened to 8.39–8.41 ms. Median time to presentation
  **increased to 41.34–41.54 ms**. On unchanged text Metal reported six
  and one zero-time callbacks respectively. The experimental layer also
  conflicted with wgpu setting maximumDrawableCount at resize. An early
  prototype raised an Objective-C exception. The timed prototype deferred
  attachment until the eleventh animated frame and reset it at window resize.
  These were fixed-size diagnostics. No alternate display link ships.
* `mtrace-off` kept CADisplayLink and switched off CAMetalLayer display sync
  in the experiment. Submission p95 exceeded 11.8 ms and the reported
  presentation intervals became highly irregular. A timestamp on an
  unsynchronized layer cannot demonstrate smoother scanout. The production
  setting stays enabled.

## Reproduce the acquisition and GPU trace

Use a disposable, uninstrumented source copy with the desktop comparison
probes. From its repository root, apply the [diagnostic patch](gpu.patch)
alone. It records the time just before registering Metal handlers, GPU
start and end timestamps from the completed command, drawable presentation
time, worker request boundaries and display ticks. The rejected platform
experiments described above are excluded from this patch.

```sh
git apply tools/ui-comparison/backpressure/gpu.patch
cd tools/ui-comparison
cargo build --release --locked --manifest-path kui/Cargo.toml --bin probe-kui
python3 - 2> local-repeat.out <<'PY'
from run import run
import tempfile
with tempfile.TemporaryDirectory() as profile:
    run("kui", "repeat", profile, 6)
PY
python3 backpressure/analyze.py --frames local-repeat.csv local-repeat.out > local-summary.csv
```

The [analyzer](analyze.py) joins GPU and presentation callbacks by the
captured submission timestamp. It associates each submission with the
latest preceding acquisition and tick. That association is approximate,
especially if requests are retried. The first 75 submissions with a
presentation callback are discarded. The summary counts zero presentation
times separately, uses positive presentation timestamps in sorted order
for intervals, and reports nearest-rank p95. Timestamps in the frame CSV
are seconds on the host time base. A missing callback at shutdown contributes
no record. All results refer to Metal’s timestamps, without measuring the
light emitted by the display.
