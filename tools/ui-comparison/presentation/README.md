# Metal presentation timing

[Measurements](summary.csv) · [Frame timestamps](frames.csv) · [Observer](trace.py) · [Wake-up experiment](pilot/README.md)

The normal suite times the app’s view callback. This diagnostic also observes
the time Metal reports for each presented drawable on Kui’s direct path, its wgpu fallback
and GPUI’s Metal renderer. Archived runs before the PR review only observed
the direct Kui path. A fallback could appear as a gap in those traces. The same observer is inserted into disposable copies
of both renderers. No instrumented binary contributes CPU or memory numbers
to the main suite. The observer adds a completion log and may perturb timing.

For each frame the observer records `CACurrentMediaTime()` immediately before
registering a handler and starting presentation, then reads the drawable’s
`presentedTime` inside that handler. The delay column includes the observer
registration, submission, queuing and compositor latency. Neither timestamp
is an input event or a measurement of light leaving the panel.

Three rotations of both text workloads run in separate launches. Each lasts
5.5 seconds. We keep callbacks for submissions from 0.8 through 3.8 seconds
after the first recorded submission, allowing the last frames to finish.
Submission gaps use the timestamp before presentation. Presentation gaps use
the positive Metal timestamps in presentation order. A zero timestamp counts
separately, so skipped presentations cannot shorten the measured intervals.
Each launch has one fewer interval than timestamps. A callback that never
arrives would be missing from this data. Gaps over 12.5 ms exceed one and a
half refresh periods on this 120 Hz display.

## Reproduction on macOS

Start in `tools/ui-comparison` after [building the two Kui probes](../README.md#allocation-and-presentation-rerun)
and GPUI. The paths below assume one Cargo registry source for the pinned
Apple platform crate. The copies use APFS cloning. Keep the temporary path
outside the repository. The observer refuses to apply twice.

```sh
work=$(mktemp -d)
for name in before kui; do
  mkdir "$work/$name"
  git -C ../.. archive 92150511 | tar -xf - -C "$work/$name"
  mkdir -p "$work/$name/tools/ui-comparison"
  cp scene.rs samples.rs "$work/$name/tools/ui-comparison/"
  cp -cR kui "$work/$name/tools/ui-comparison/"
done
rsync -a "$base/crates/" "$work/before/crates/"
rsync -a ../../crates/ "$work/kui/crates/"
cp "$base/Cargo.lock" "$work/before/"
cp ../../Cargo.lock "$work/kui/"
cp -cR gpui "$work/kui/tools/ui-comparison/"
cp -cR "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/gpui_platform_apple-0.3.0 "$work/apple"
python3 presentation/trace.py instrument "$work/apple/src/metal_renderer.rs" \
  "$work/before/crates/kui-wgpu/src/metal.rs" "$work/kui/crates/kui-wgpu/src/metal.rs"
first="$work/before/tools/ui-comparison"
second="$work/kui/tools/ui-comparison"
cargo build --release --offline --manifest-path "$second/gpui/Cargo.toml" \
  --config "patch.crates-io.gpui_platform_apple.path=\"$work/apple\"" --bin probe-gpui
for path in "$first" "$second"; do
  cargo build --release --offline --locked --manifest-path "$path/kui/Cargo.toml" --bin probe-kui
done
python3 presentation/trace.py run "$first/kui/target/release/probe-kui" \
  "$second/kui/target/release/probe-kui" "$second/gpui/target/release/probe-gpui" \
  --frames local-frames.csv >local-presentation.csv
```

## Locating long intervals

```sh
python3 presentation/analyze.py --late local-gaps.csv <presentation/frames.csv >local-pooled.csv
```

The [pooled results](pooled.csv) calculate intervals only within launches.
Each [late frame](gaps.csv) is the frame at the end of a presentation gap
above 12.5 ms. Its zero-based index is in submission order within that
launch. The last three columns give the submission interval ending at that
frame, then the following two intervals. All timestamps in this run were
positive. A gap in the last column means the delayed presentation
corresponded to a frame that had already been submitted well before the
submission stream stalled. Timing alone does not establish the cause.
