# Reproducing the desktop comparison

[Latest results](../../docs/ui-comparison-cleanup.md) · [Reproduce](#post-cleanup-rerun) · [Latest gallery](cleanup-run/screenshots/README.md)

The gallery covers all seven scenes.
Earlier studies retain their measurements. Recreate their window captures
with the corresponding suite commands before running the screenshot checks.

## Stability checks

Run `python3 tools/ui-comparison/stability.py` from the repository root
in a graphical macOS session with the display awake. It builds just the
Kui probe and its helpers in a separate optimized Cargo profile. No
other GUI frameworks or screen recording permissions are needed.

The run exercises all seven scenes, wgpu fallback, display pacing and
worker toggles, opt-in frame overlap, and three simulated device losses.
It checks 270 successful submissions and 120 frame timing samples per
launch, 100 AppKit menu restores, and 50 worker wakes per pacing mode.
The idle scene is forced to redraw for this check. Use the quiet suite
for idle memory or performance measurements.

To check output against a previous build, pass `--baseline DIRECTORY`
containing its `verify` and `labels` example executables. This compares
five scenes through frame 1,440 and four text workloads. Build both
versions against the same installed fonts. The [delayed worker
test](overlap/README.md#validation) exercises invalidation under forced
backpressure in a disposable tree.

### Stability run on 18 December 2026

The [post-cleanup rerun](../../docs/ui-comparison-cleanup.md) compares
performance and memory with the [previous default](../../docs/ui-comparison-footprint.md).
The checks below verify behavior.

| Area | Decision | Regression check |
| --- | --- | --- |
| Metal | Keep direct submission for supported single passes. Use wgpu for busy slots, oversized pages and atlas samples outside known shelves. | [Pixel parity and slot reuse](../../crates/kui-wgpu/src/metal/submit.rs), [nearest sampling](../../crates/kui-wgpu/tests/capture.rs) |
| Pacing | Keep overlap opt-in. Use actual animation state on retries. | All 50 delayed wakes arrived while 26 prepared frames were invalidated. |
| Resource retirement | A failed handoff preserves pending drops. | [Timeout and resize sequence](../../crates/kui-core/tests/path.rs) |
| Native menus | Keep system shortcuts and avoid accumulating duplicates. | [100 menu restores](menu/check.rs), including Copy and Services |
| Text | Keep lazy font indexing and one initial span per nonempty line. | All 20 rendering checkpoints and all four text fingerprints matched the pre-cleanup build. |
| Experiments | Keep smaller CPU atlases, omitted Edit menus and injected worker delays out of defaults. | [Investigation](../../docs/ui-comparison-footprint.md#where-the-memory-went) |

On the M3 Pro, the 14 live configurations completed 3,780 successful
frame submissions. Three forced losses each reopened the device once.
Both normal and overlapping wake tests received 50 acknowledgements.
The Rust workspace run passed 3,561 tests across 296 suites with 24
ignored. Native and WebAssembly portable-core checks agreed. The Linux
ARM64 GUI and WebAssembly renderer were compile-checked only.

From the repository root, the broader checks are

```sh
KUI_REQUIRE_GPU=1 nu scripts/test.nu -j 5
cargo clippy --locked --no-deps -p kui-core -p kui-native -p kui-wgpu --lib --tests -- -D warnings
nu scripts/portable-core-smoke.nu
cargo check --locked --target wasm32-unknown-unknown -p kui-wgpu
cargo check --locked -p kui-native --no-default-features
```

## Earlier comparisons

[Previous results](../../docs/ui-comparison-quiet.md) · [Quiet rerun](#quiet-rerun)

[Previous results](../../docs/ui-comparison-latency.md) · [Allocation and presentation rerun](#allocation-and-presentation-rerun)

[Heap study](../../docs/ui-comparison-pacing.md) · [Heap and pacing rerun](#heap-dashboard-and-pacing-rerun)

[Previous results](../../docs/ui-comparison-residency.md) · [Memory and update rerun](#memory-and-update-rerun)

[Native Metal results](../../docs/ui-comparison-metal.md) · [Run the sample apps](#native-metal-and-sample-apps)

**GPUI correction.** The old files mark the original executable as `gpui-no-font-kit`. Its macOS platform had no working text backend. Discard its idle and text comparisons. The updated GPUI probe explicitly enables `gpui_platform/font-kit`. Both comparison runners first ask that executable to rasterize three characters and fail on empty glyphs. Use [the new study](../../docs/ui-comparison-profiles.md) and [its samples](profile.jsonl) for GPUI.

See [the report](../../docs/ui-comparison.md) for interpretation. These small apps live in isolated workspaces so benchmark dependencies do not enter Kui's root lockfile. The runner is macOS-specific. Use a logged-in desktop, an awake display, a Rust toolchain, the Apple development tools including Metal, Python 3 and Node with npm. Run from this directory. Each runtime test opens a real window and can take keyboard focus.

```sh
for app in gpui iced egui kui; do
  (cd "$app" && cargo build --release --locked) || exit 1
done
(cd electron && npm ci && ./node_modules/.bin/electron --version)
python3 run.py 3 > local.jsonl
python3 summary.py < local.jsonl
python3 variants.py > local-variants.jsonl
python3 summary.py < local-variants.jsonl
python3 builds.py > local-builds.jsonl
du -sh electron/node_modules/electron/dist/Electron.app
```

Leave Cargo's target directory at its default. Run the steps serially. The main batch opens 45 windows in rotation, the secondary one 12. The two batches use separate temporary Electron profiles. Each app runs on its own and the sampler terminates only that instance after collecting statistics. Closing, covering or resizing the windows can change the results. Compilation and other workload can also affect them.

## Files

- [Main launches](runs.jsonl), [variant launches](variants.jsonl), [per-scene summary](results.csv) and [build timings](builds.jsonl) are the saved measurements. Use `cat runs.jsonl variants.jsonl | python3 summary.py` to regenerate the CSV.
- [Scene](scene.rs) supplies the Rust counters, text, shade and monotonic timestamps. The probes are [GPUI](gpui/src/main.rs), [iced](iced/src/main.rs), [egui](egui/src/main.rs), [Kui](kui/src/main.rs) and [Electron](electron/main.cjs) with [DOM](electron/index.html) and [Canvas](electron/canvas.html).
- [run.py](run.py) times the first line from process launch, drains updates for 600 ms, then samples a 1.5 s interval. It reads CPU time in Mach ticks via `proc_pid_rusage`, converts using the host timebase, checks the process tree against the ending sample and totals the CPU deltas. Memory is the ending sum in MiB. A run with no active cadence fails. Inspect stderr if a launch fails.
- [summary.py](summary.py) takes a median across launches per metric. Interval p95 uses nearest rank within each launch. Idle has no requested animation, so zeroes in cadence columns with no samples mean unavailable. Raw intervals are in microseconds. The 12.5 ms threshold is 1.5 intervals at 120 Hz. It does not count actual missed presents.
- [variants.py](variants.py) uses direct drawing for GPUI and egui, Canvas 2D for Electron and a 4 MiB text cache estimate for Kui. It builds and copies the alternate Rust executables to temporary storage and restores default builds before collecting data.
- [builds.py](builds.py) uses one temporary empty target directory per framework, the cached Cargo registry, offline release builds, one clean sample, then three builds after updating the app source mtime. The script's `relink` field includes recompiling the application. It also records executable byte counts. The host needs enough free disk for a full new target at a time.

## Kui optimization comparison

For the [profiling study](../../docs/ui-comparison-profiles.md), put the same harness in a temporary copy of the baseline. The patch restores the [first round of Kui changes](../../docs/ui-comparison-followup.md), which had no separate Git commit. Omit the patch step to compare directly with the initial source. These commands run from this directory on macOS.

```sh
base=$(mktemp -d)
git -C ../.. archive 92150511 | tar -xf - -C "$base"
git -C "$base" apply < round1.patch
mkdir -p "$base/tools/ui-comparison"
cp scene.rs samples.rs "$base/tools/ui-comparison/"
mkdir -p "$base/tools/ui-comparison/kui"
cp -R kui/Cargo.toml kui/Cargo.lock kui/src kui/examples "$base/tools/ui-comparison/kui/"
git -C "$base" apply < old-lock.patch
old="$base/tools/ui-comparison/kui"
cargo build --locked --release --manifest-path "$old/Cargo.toml" --example labels --bin probe-kui
cargo build --locked --release --manifest-path kui/Cargo.toml --example labels --bin probe-kui
cargo build --locked --release --manifest-path gpui/Cargo.toml --bin probe-gpui --example coretext
gpui/target/release/probe-gpui --check-text
gpui/target/release/examples/coretext > local-coretext.csv
python3 labels.py "$old/target/release/examples/labels" kui/target/release/examples/labels > local-labels.csv
python3 memory.py "$old/target/release/probe-kui" kui/target/release/probe-kui gpui/target/release/probe-gpui > local-memory.csv
python3 compare.py "$old/target/release/probe-kui" kui/target/release/probe-kui gpui/target/release/probe-gpui --scenes text repeat idle grid > local-pairs.jsonl
python3 summary.py --profile < local-pairs.jsonl
```

The four scenes in [profile.csv](profile.csv) use 75 launches including warmups. `repeat` requests an animation frame and formats the same strings each time. `text` increments all 25 counters. [memory.py](memory.py) opens three additional windows and samples each for 12 seconds. It reads macOS `footprint -f bytes` dirty categories three times. These instrumented samples are separate from the timed trials. [The platform example](gpui/examples/coretext.rs) compares direct GPUI line layout with its old placeholder, bypassing the window cache and GPU. It uses the macOS process clock.

[compare.py](compare.py) warms each binary once, then rotates the three binaries through every launch order for each workload. The default run opens 57 windows one at a time. Use `--scenes text` for just the changing labels. The samples now use macOS rusage v4, which adds retired instructions, kernel CPU time, and the process lifetime peak physical footprint. The latter is only recorded for single-process probes. The gap to the second callback is in the app's own clock. Summing that with the external startup reading approximates a second view milestone.

[labels.py](labels.py) runs ten alternating pairs of the [headless example](kui/examples/labels.rs). The example measures 340 of 400 frames per case at 2× scale with installed fonts and a shared native session per process. It checks 14 frames per case, outside the timed interval, by comparing fingerprints of the quad count, kinds, screen rectangles and sampled glyph bytes. Compare only on the same host and Rust toolchain. The atlas can pack the same pixels at different locations. This check ignores locations in the atlas. It does not check the final GPU composition.

For [Kui's own phase timings](profile-phases.csv), use the same old and current probe directories. The optional instrumentation dumps the native 120-sample ring after 240 frames. [phases.py](phases.py) opens another eight windows and emits median and nearest-rank p95 values. Rebuild without `frame-stats` before repeating the main benchmark.

```sh
cargo build --locked --release --manifest-path "$old/Cargo.toml" --features frame-stats
cargo build --locked --release --manifest-path kui/Cargo.toml --features frame-stats
python3 phases.py "$old/target/release/probe-kui" kui/target/release/probe-kui > local-phases.csv
```

## Native Metal and sample apps

[Study](../../docs/ui-comparison-metal.md) · [Results](native.csv) · [Raw data](native.jsonl)

Build the five probes as above. Select one scene with `SCENE`. A service dashboard, moving queue and multilingual preview share [row data](samples.rs) in Rust. [Electron](electron/samples.html) implements the same generator in JavaScript and reuses DOM nodes. Each example below runs until you close its window or stop the process.

```sh
SCENE=monitor kui/target/release/probe-kui >/dev/null
SCENE=queue gpui/target/release/probe-gpui >/dev/null
SCENE=scripts iced/target/release/probe-iced >/dev/null
SCENE=monitor egui/target/release/probe-egui >/dev/null
PROBE_PROFILE=$(mktemp -d) SCENE=queue electron/node_modules/.bin/electron electron >/dev/null
```

To reproduce the saved comparison against the build immediately before this round, run from this directory. The two patches reconstruct the previous worktree on top of the repository revision. The old probe lockfile omits the new Metal dependencies. Use the regular release builds for every probe, without extra features. Leave `KUI_NATIVE_METAL` unset for the suite.

```sh
base=$(mktemp -d)
git -C ../.. archive 92150511 | tar -xf - -C "$base"
git -C "$base" apply < round1.patch
git -C "$base" apply < round2.patch
mkdir -p "$base/tools/ui-comparison/kui"
cp scene.rs samples.rs "$base/tools/ui-comparison/"
cp -R kui/Cargo.toml kui/Cargo.lock kui/src kui/examples "$base/tools/ui-comparison/kui/"
git -C "$base" apply < old-lock.patch
old="$base/tools/ui-comparison/kui"
cargo build --locked --release --manifest-path "$old/Cargo.toml" --bin probe-kui
before="$old/target/release/probe-kui"
rustc --edition 2024 --test samples.rs -o "$base/check" && "$base/check"
python3 metal_ab.py > local-metal-ab.jsonl
python3 summary.py --profile < local-metal-ab.jsonl
python3 suite.py "$before" --out "$base/screenshots" > local-suite.jsonl
python3 summary.py --profile < local-suite.jsonl
python3 memory.py "$before" kui/target/release/probe-kui gpui/target/release/probe-gpui > local-trace.csv
python3 memory.py --scene idle "$before" kui/target/release/probe-kui gpui/target/release/probe-gpui > local-idle.csv
```

[metal_ab.py](metal_ab.py) alternates `KUI_NATIVE_METAL=0` and `1` on one executable. It discards a warmup per mode and scene and keeps four pairs each for text and repeat. See [medians](metal-ab.csv) and [launches](metal-ab.jsonl).

[suite.py](suite.py) needs Swift, ImageMagick 7 (`magick`) and permission to capture app windows on macOS. It compiles [window.swift](window.swift) in a temporary directory. It selects a visible layer-zero window owned by the launched PID and asks `screencapture` for that window only. It rejects missing captures and near-uniform content below the top 15%. Check the PNGs for missing rows, fonts and incorrect output. Pixel variance alone cannot detect those problems.

The full suite opens 159 windows in sequence. It takes a warmup per build, three rotations of all six builds on seven scenes, then three reverse rotations of the two Kui builds and GPUI on text, repeat and idle. In the third rotation it takes one screenshot of each window after measuring. The default destination is `screenshots/`. Use a new `--out` directory to keep the saved results intact. For a quick check of the three apps in two frameworks, run the following.

```sh
python3 suite.py "$before" --smoke --apps kui gpui --scenes monitor queue scripts --out "$base/checks"
```

## Memory and update rerun

[Report](../../docs/ui-comparison-residency.md) · [Results](residency.csv) · [Raw launches](residency.jsonl) · [Active trace](residency-memory.csv) · [Idle trace](residency-idle.csv)

Start with the five release builds at the top of this page. Use a Mac with a graphical desktop and the capture tools described above. Keep the display awake and the probe window visible. Clear any overrides for frame latency, native Metal and frame pacing. The following builds `before` from the source at the start of the memory work, including the first direct Metal implementation. This baseline already uses the current probe lockfile.

```sh
base=$(mktemp -d)
git -C ../.. archive 92150511 | tar -xf - -C "$base"
for patch in round1.patch round2.patch round3.patch; do
  git -C "$base" apply < "$patch" || exit 1
done
old="$base/tools/ui-comparison/kui"
mkdir -p "$old"
cp scene.rs samples.rs "$base/tools/ui-comparison/"
cp -R kui/Cargo.toml kui/Cargo.lock kui/src kui/examples "$old/"
cargo build --locked --release --manifest-path "$old/Cargo.toml" --bin probe-kui
cp "$old/target/release/probe-kui" "$base/before"
before="$base/before"
after=kui/target/release/probe-kui
gpui=gpui/target/release/probe-gpui
python3 suite.py "$before" --out "$base/screenshots" > local-residency.jsonl
python3 summary.py --profile < local-residency.jsonl > local-residency.csv
python3 memory.py "$before" "$after" "$gpui" > local-residency-memory.csv
python3 memory.py --scene idle "$before" "$after" "$gpui" > local-residency-idle.csv
```

For the [worker wake samples](residency-wake.csv) and internal timings for [changing](residency-phases.csv) and [unchanged](residency-repeat-phases.csv) labels, continue from the same directory. Build the instrumented probe in a separate target so the main build stays unchanged.

```sh
cargo build --locked --release --manifest-path "$old/Cargo.toml" --example wake --bin probe-kui --features frame-stats
cargo build --locked --release --manifest-path kui/Cargo.toml --target-dir "$base/latest" --example wake --bin probe-kui --features frame-stats
python3 wake.py "$old/target/release/examples/wake" "$base/latest/release/examples/wake" > local-wake.csv
python3 phases.py "$old/target/release/probe-kui" "$base/latest/release/probe-kui" > local-phases.csv
python3 phases.py --scene repeat "$old/target/release/probe-kui" "$base/latest/release/probe-kui" > local-repeat-phases.csv
```

[The wake example](kui/examples/wake.rs) waits 600 ms after setup. It sends 50 worker wakes at least 40 ms apart, waiting for an acknowledgement from the view before scheduling another. [The runner](wake.py) alternates four pairs of binaries and records each worker-to-view and event-to-view interval in microseconds. It terminates each probe after receiving all samples. Neither clock includes presentation. The independent phase test times view, layout, render submission and maintenance on continuous updates.

The [preliminary measurements](preliminary/README.md) predate the final prefetch and shader selection changes. The [CPU recheck](preliminary/residency-recheck.csv) and [raw launches](preliminary/residency-recheck.jsonl) used a different launch order with no other frameworks interleaved. We repeated that workload on the final build as a [separate check](residency-recheck.csv) with [36 launches](residency-recheck.jsonl). We also ran [four additional pairs of internal timings](residency-phases-recheck.csv) to check variability on changing labels. Run each check separately from the full suite. For the first command, use the ordinary release probes from before enabling frame statistics. For the second, use the instrumented probes.

```sh
python3 suite.py "$before" --apps before kui --scenes text repeat monitor scripts --out "$base/recheck" > local-recheck.jsonl
python3 summary.py --profile < local-recheck.jsonl
python3 phases.py "$old/target/release/probe-kui" "$base/latest/release/probe-kui" > local-phases-recheck.csv
```

## Heap, dashboard and pacing rerun

[Report](../../docs/ui-comparison-pacing.md) · [Medians](pacing.csv) · [Launches](pacing.jsonl) · [Pooled intervals](pacing-cadence.csv)

Use the desktop setup above and run from `tools/ui-comparison`. Build the other four current release probes using the instructions at the top. The fourth patch reconstructs the preceding version of Kui, including adaptive buffering, over the first three patches. The probe lockfile and scene definitions are identical for the two builds.

```sh
base=$(mktemp -d)
git -C ../.. archive 92150511 | tar -xf - -C "$base"
for patch in round1.patch round2.patch round3.patch round4.patch; do
  git -C "$base" apply < "$patch" || exit 1
done
old="$base/tools/ui-comparison/kui"
mkdir -p "$old"
cp scene.rs samples.rs "$base/tools/ui-comparison/"
cp -R kui/Cargo.toml kui/Cargo.lock kui/src kui/examples "$old/"
for app in "$old" kui; do
  cargo build --release --locked --manifest-path "$app/Cargo.toml" --bin probe-kui --example verify --example labels || exit 1
done
prev="$old/target/release"
cp "$prev/probe-kui" "$base/before"
python3 verify.py "$prev/examples/verify" kui/target/release/examples/verify > local-verify.csv
python3 labels.py "$prev/examples/labels" kui/target/release/examples/labels > local-labels.csv
python3 suite.py "$base/before" --out "$base/screenshots" > local-pacing.jsonl
python3 summary.py --profile <local-pacing.jsonl >local-pacing.csv
python3 cadence.py <local-pacing.jsonl >local-cadence.csv
```

[The deterministic check](kui/examples/verify.rs) runs the same view code headlessly for 1,440 frames per scene. [verify.py](verify.py) compares cumulative hashes of each quad's type, position, dimensions, color, and glyph texels. Atlas positions can differ. A mismatch stops the run. This complements the native window captures where the animation counters advance independently. [cadence.py](cadence.py) pools the raw callback intervals by build and workload. It reports the nearest-rank p95, p99 and counts above 12.5 ms. [summary.py](summary.py) gives each launch equal weight when summarizing its p95.

For the diagnostic runs below, keep the non-instrumented binaries from the previous step. The first pair of commands adds the 120-frame timings. Run each measurement sequentially, with the display awake.

```sh
cargo build --release --locked --manifest-path "$old/Cargo.toml" --features frame-stats --bin probe-kui --example wake
cargo build --release --locked --manifest-path kui/Cargo.toml --target-dir "$base/latest" --features frame-stats --bin probe-kui --example wake
next="$base/latest/release"
python3 wake.py "$prev/examples/wake" "$next/examples/wake" > local-wake.csv
for scene in text repeat monitor; do
  python3 phases.py --scene "$scene" "$prev/probe-kui" "$next/probe-kui" >"local-$scene-phases.csv"
done
for scene in monitor idle text; do
  python3 memory.py --scene "$scene" --heap-out "local-$scene-heap.csv" "$base/before" kui/target/release/probe-kui gpui/target/release/probe-gpui >"local-$scene-memory.csv"
done
```

The optional `--heap-out` flag runs macOS `heap -q --showSizes` after the 12-second memory sample. The CSV gives live counts for each allocation size and a subset classified as non-objects by the tool. The parser checks total bytes and counts against the reported totals. These snapshots include the OS frameworks loaded into the process. They cannot measure allocation churn or assign every allocation to a Rust call site. This diagnostic requires a Mac that permits inspection of the launched probes.

To recheck the two text workloads with a longer timing window, run [compare.py](compare.py) on the original uninstrumented releases. The [launches](pacing-text-recheck.jsonl), [medians](pacing-text-recheck.csv) and [callback counts](pacing-text-cadence.csv) use `after` to denote the new Kui build. The six rotations cover every launch order of the three builds.

```sh
python3 compare.py "$base/before" kui/target/release/probe-kui gpui/target/release/probe-gpui --scenes text repeat --duration 3 >local-text-recheck.jsonl
python3 summary.py --profile <local-text-recheck.jsonl >local-text-recheck.csv
python3 cadence.py <local-text-recheck.jsonl >local-text-cadence.csv
```

## Allocation and presentation rerun

[Report](../../docs/ui-comparison-latency.md) · [Launches](latency.jsonl) · [Medians](latency.csv) · [Callback intervals](latency-cadence.csv)

The previous Kui build is the result of the heap and pacing study. Apply the
fifth patch as well as the first four to reconstruct that version. The two
builds have identical sample apps and probe options. Start in this directory
with the other frameworks built as described above.

```sh
base=$(mktemp -d)
git -C ../.. archive 92150511 | tar -xf - -C "$base"
for patch in round1.patch round2.patch round3.patch round4.patch round5.patch; do
  git -C "$base" apply < "$patch" || exit 1
done
old="$base/tools/ui-comparison/kui"
mkdir -p "$old"
cp scene.rs samples.rs "$base/tools/ui-comparison/"
cp -R kui/Cargo.toml kui/Cargo.lock kui/src kui/examples "$old/"
for app in "$old" kui; do
  cargo build --release --locked --manifest-path "$app/Cargo.toml" --bin probe-kui --example verify --example labels || exit 1
done
prev="$old/target/release"
cp "$prev/probe-kui" "$base/before"
python3 verify.py "$prev/examples/verify" kui/target/release/examples/verify > local-verify.csv
python3 labels.py "$prev/examples/labels" kui/target/release/examples/labels > local-labels.csv
python3 suite.py "$base/before" --out "$base/screenshots" > local-latency.jsonl
python3 summary.py --profile <local-latency.jsonl >local-latency.csv
python3 cadence.py <local-latency.jsonl >local-latency-cadence.csv
```

Repeat the [three-second text comparisons, wake, phase and heap commands](#heap-dashboard-and-pacing-rerun)
with these paths. Keep the saved baseline for comparison after enabling
frame statistics. Run the [Metal observer](presentation/README.md) and
[allocation stack probe](stacks/README.md) separately. Each uses extra
instrumentation which would affect the ordinary benchmark. The
[direct wake-up experiment](presentation/pilot/README.md) is optional
and runs only on disposable copies of the baseline.

Two extra checks use the same binaries. The [dashboard and grid recheck](latency-load-recheck.csv)
uses all launch orders. The [idle recheck](latency-idle-recheck.csv) records the view count
alongside each physical memory sample so an unexpected redraw is visible.

```sh
python3 compare.py "$base/before" kui/target/release/probe-kui gpui/target/release/probe-gpui --scenes monitor grid --duration 3 >local-load-recheck.jsonl
python3 summary.py --profile <local-load-recheck.jsonl >local-load-recheck.csv
python3 cadence.py <local-load-recheck.jsonl >local-load-cadence.csv
python3 memory.py --scene idle "$base/before" kui/target/release/probe-kui gpui/target/release/probe-gpui >local-idle-recheck.csv
```

## Quiet rerun

[Report](../../docs/ui-comparison-quiet.md) · [Final audit](quiet-run/steady/audit.csv) · [Final medians](quiet-run/steady/suite.csv) · [Initial audit](quiet-run/audit.csv) · [Backpressure experiments](backpressure/README.md) · [RSS attribution](rss/README.md) · [Font allocation census](stacks/catalog.md)

Start in this directory on an awake Mac with screen recording permission,
ImageMagick and the other four apps built as at the top of this page.
Use a separate temporary directory for each run. The sixth patch restores
the Kui version used for the previous allocation and presentation study.

```bash
set -e
base=$(mktemp -d)
git -C ../.. archive 92150511 | tar -xf - -C "$base"
for patch in round{1..6}.patch; do
  git -C "$base" apply < "$patch"
done
old="$base/tools/ui-comparison/kui"
mkdir -p "$old"
cp scene.rs samples.rs "$base/tools/ui-comparison/"
cp -R kui/Cargo.toml kui/Cargo.lock kui/src kui/examples "$old/"
for app in "$old" kui; do
  cargo build --release --locked --manifest-path "$app/Cargo.toml" --bin probe-kui --example verify --example labels
done
export previous="$old/target/release" before="$base/before"
cp "$previous/probe-kui" "$before"
cargo build --release --locked --manifest-path "$old/Cargo.toml" --features frame-stats --bin probe-kui --example wake
export instrumented="$base/stats/release"
cargo build --release --locked --manifest-path kui/Cargo.toml --target-dir "$base/stats" --features frame-stats --bin probe-kui --example wake
```

In the same shell follow [Metal presentation timing](presentation/README.md#reproduction-on-macos)
from `work=$(mktemp -d)` through the final build loop. Skip the observer run
there. The suite invokes it separately. Wait for other builds to finish.

```bash
export first second trace_gpui="$second/gpui/target/release/probe-gpui"
python3 -m unittest test_quiet
caffeinate -di bash quiet-suite.sh "$base/results"
```

[quiet-suite.sh](quiet-suite.sh) accepts an optional second argument to
run one stage. Choices are `headless`, `desktop`, `text`, `load`,
`presentation`, `phases`, `memory`, `stacks`, `rss` and `paired`. Use a fresh
directory for a repeated stage. Reusing a directory replaces stage data
and appends to the audit, which invalidates the full-suite counts.
The checker expects each stage exactly once, including any paired run. Older scripts run without a guard unless `KUI_QUIET_LOG` names
a writable CSV.

[quiet.py](quiet.py) waits for a half-second at ≤20% host CPU busy with
no detected compiler or linker at either end. It samples process names
every half-second during the probe and once on exit. It retries on any
compiler match. For desktop measurements the limit is 20% mean background
CPU during the measured interval, subtracting process tree CPU from
host busy time across all cores. For diagnostics it is 30% total mean CPU
including the probe. The audit records warmups, accepted measurements and
rejected attempts. Deterministic output checks are untimed. Brief bursts,
GPU use and unrelated I/O can escape these checks.

An additional check runs the two uninstrumented Kui builds consecutively
on all six active scenes. It rotates which goes first and retries **both**
if either launch exceeds 15% mean background CPU or the pair overlaps a
detected build. The preflight limit is also 15%. The busier background
reading goes into `paired-audit.csv`. Per-launch readings stay in
`paired.jsonl`. This check is separate from the three-way comparison.

```bash
caffeinate -di bash quiet-suite.sh "$base/results" paired
```

For the final lower-load pass, repeat the desktop, text and load stages
in a new directory. This mode sets a 15% limit for preflight and background
CPU across all six builds. The checker validates counts, the audit and the
screenshot inventory and prints the matched results for an entire run,
including the optional passes when present.

```bash
caffeinate -di bash quiet-suite.sh "$base/results/steady" steady
python3 check_quiet.py "$base/results"
```

## Memory and callback timing

[Results](../../docs/ui-comparison-footprint.md) · [Medians](default-run/suite.csv) · [Load audit](default-run/audit.csv)

Use the [quiet rerun preparation](#quiet-rerun) with two changes.
Apply `round{1..7}.patch` to reconstruct the previous build. Add
`--example catalog` alongside `--example labels` for both builds. The
seventh patch contains the previous font catalog and Metal setup changes.
Prepare the Metal observer binaries in disposable trees as before.
After exporting the paths in that section, run the following commands
in place of the timing commands there.

```bash
unset KUI_OVERLAP_FRAME
out="$base/default-run"
mkdir -p "$out"
bash menu/check.sh "$base/menu"
python3 stacks/catalog.py "$previous/examples/catalog" kui/target/release/examples/catalog >"$out/catalog.csv"
export KUI_STRICT_LOAD=1
caffeinate -di bash quiet-suite.sh "$out"
caffeinate -di bash quiet-suite.sh "$out" paired
KUI_QUIET_LOG="$out/overlap-audit.csv" caffeinate -di python3 paired.py --overlap >"$out/overlap.jsonl"
python3 summary.py --profile <"$out/overlap.jsonl" >"$out/overlap.csv"
python3 cadence.py <"$out/overlap.jsonl" >"$out/overlap-cadence.csv"
python3 check_quiet.py "$out" --strict
```

These commands test the final default. To repeat the first pass with
[overlap enabled](footprint-run/suite.csv), use a fresh output directory
and set `export KUI_OVERLAP_FRAME=1` before running the suite. The
[on/off comparison](footprint-run/overlap.csv) runs independently of
the parent setting. It was collected once after the first pass.

Here the main suite already uses a 15% limit for host CPU before launch
and for mean background CPU in the timed desktop windows. The separate
`steady` stage is redundant. The untimed allocation census and native
menu checks run before the suite. The [font scans](rss/catalog/README.md),
[menu experiments](menu/README.md) and [overlap tests](overlap/README.md)
are independent investigations. Their instrumentation stays out of the
release executables. The last [paired experiment](paired.py)
alternates overlap on and off in the same release executable. Both
launches in a pair must pass the load check together.

## Post-cleanup rerun

[Report](../../docs/ui-comparison-cleanup.md) · [Medians](cleanup-run/suite.csv) · [Paired releases](cleanup-run/paired.csv) · [Idle recheck](cleanup-run/recheck/idle.csv) · [Screenshots](cleanup-run/screenshots/README.md)

Follow [Memory and callback timing](#memory-and-callback-timing) with
`round{1..8}.patch` and `out="$base/cleanup-run"`. The [eighth patch](round8.patch)
reconstructs the last default before the stability cleanup. This run used
the saved release binary for the baseline and separate instrumented
builds for the diagnostics. Keep overlap unset and the strict load guard
enabled. Use a fresh directory so earlier audit rows stay separate.

For the headless, idle and unchanged text rechecks, use the same shell
after the main suite passes. Each labels file contains ten more trials
per build. Each desktop recheck cycles through all six launch orders twice.

```bash
mkdir "$out/recheck"
for round in 1 2; do
  KUI_QUIET_LOG="$out/recheck/labels-audit.csv" caffeinate -di python3 labels.py \
    "$previous/examples/labels" kui/target/release/examples/labels >"$out/recheck/labels-$round.csv"
done
for scene in idle repeat; do
  KUI_QUIET_LOG="$out/recheck/$scene-audit.csv" caffeinate -di python3 compare.py \
    "$before" kui/target/release/probe-kui gpui/target/release/probe-gpui \
    --duration 3 --rounds 12 --scenes "$scene" >"$out/recheck/$scene.jsonl"
  python3 summary.py --profile <"$out/recheck/$scene.jsonl" >"$out/recheck/$scene.csv"
done
python3 cadence.py <"$out/recheck/repeat.jsonl" >"$out/recheck/repeat-cadence.csv"
```
