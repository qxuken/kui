# Overlap animation preparation with drawable acquisition

The [prior trace](../backpressure/repeat.csv) captured a p95 interval of 8.345 ms between display-link ticks, 8.631 ms between drawable acquisitions and 8.649 ms between submissions. A drawable arrived a median 0.527 ms after the most recent tick. The view used to wait for both. With `KUI_OVERLAP_FRAME=1`, the runner starts the view on the display tick while the worker is still acquiring the drawable for a continuing animation. AppKit stays free to process input if the display list finishes first. A parked frame retains timing and viewport metadata alongside the core's one existing display list.

A mutable core loan to an app or host, input, a new redraw, resizing, losing the surface and acquisition timeout invalidate that pending list. The worker continues to own the drawable until the main thread takes it. The replacement frame carries forward unread texture drops and drains deferred text maintenance. Capture requests and app effects run with the view. A worker completion only submits a still-valid frame. A superseded list never records a presentation. The [paired study](../../../docs/ui-comparison-footprint.md) found a CPU cost, so overlap is disabled by default. Idle windows, resizes and hosts without a display link take the regular path.

## Validation

[Validation log](validation.txt) from an isolated copy of the preceding build with only the new pacing changes. Each of four 270-frame smoke launches returned all 120 phase samples. The first columns after the configuration are total view callbacks and phase sample count. Views can outnumber the smoke target during startup. The last number is median measured frame work in ms. The worker probe records acknowledged wakes, median and maximum worker-to-view delay in µs.

The ordinary wake test received all 50 acknowledgements, median 146 µs. The stress probe inserted a 12 ms delay in the worker after each drawable came back, animated continuously and sent another wake 300 µs after each acknowledgement. It recorded 25 pending-frame invalidations and all 50 acknowledgements. These are synthetic scheduling tests. Neither the delay nor the diagnostic print runs in the production app.

To repeat on macOS, run from `tools/ui-comparison` using a temporary tree outside the workspace. These commands validate the current build. Use the same revision of the core, runner and renderer. The current runner relies on `Core::try_output` when a submission is skipped.

```bash
set -e
out=$(mktemp -d)
git -C ../.. archive HEAD | tar -xf - -C "$out"
rsync -a ../../crates/ "$out/crates/"
cp ../../Cargo.lock "$out/"
dest="$out/tools/ui-comparison"
mkdir -p "$dest/kui"
cp scene.rs samples.rs "$dest/"
cp -R kui/Cargo.toml kui/Cargo.lock kui/src kui/examples "$dest/kui/"
app="$dest/kui"
cargo build --release --locked --manifest-path "$app/Cargo.toml" --features frame-stats,kui-native/smoke --bin probe-kui
cp "$app/target/release/probe-kui" "$out/stats"
cargo build --release --locked --manifest-path "$app/Cargo.toml" --example wake
cp "$app/target/release/examples/wake" "$out/wake"
python3 overlap/instrument.py "$out"
cargo build --release --locked --manifest-path "$app/Cargo.toml" --example wake
cp "$app/target/release/examples/wake" "$out/delayed"
caffeinate -di python3 overlap/validate.py "$out" > "$out/validation.txt" 2>&1
grep -v '^invalidated_pending_frame' "$out/validation.txt"
grep -q '^checked_parked_atlas_edit' "$out/validation.txt"
grep -c '^invalidated_pending_frame' "$out/validation.txt"
```

## Pilot

In two launches per scene, pooled [callback p95](cadence.csv) moved from 9.057 ms to 8.378 ms on unchanged text and from 8.938 ms to 8.432 ms on changing text. GPUI measured 8.372 and 8.390 ms respectively. [Metal timing](metal.csv) measured p95 presentation intervals of 8.334 ms on both Kui builds in both scenes. Starting work earlier increased median submission-to-presentation time by 0.34–0.40 ms. There was one interval over 12.5 ms on the new path. No zero presentation timestamps were recorded.

These [launches](pilot.jsonl) and [medians](summary.csv) are exploratory and had no machine load gate. The pilot preceded the final checks to avoid redundant acquisition checks and clear timed-out lists. Use the main comparison for performance decisions. To reproduce the pilot with fresh builds, call [run.py](../run.py)'s `run(name, scene, temporary_profile, 2.1, binary)` on repeat then text, in before, after, GPUI order, then in the reverse order for both scenes. Use absolute paths for each binary. Generate the CSVs with `python3 summary.py --profile` and `python3 cadence.py` from the JSONL. Use [presentation/trace.py](../presentation/README.md)'s `capture` once per Kui build and scene in a separate run with the observer enabled.
