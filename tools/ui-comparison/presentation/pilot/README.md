# Direct drawable wake pilot

**Experimental only.** When a display tick finds Metal acquisition outstanding, let the worker wake the frame directly and skip a redundant winit redraw. The worker still calls nextDrawable off the UI thread. The presentation trace and patch keep the timeout in the display beat. Earlier callback trials stored the same deadline on the link target.

On the 120 Hz M3 Pro, four pairs per scene (direct files) overlapped unrelated builds. In a quieter three-pair recheck, median CPU per changing update fell from 0.468 to 0.447 ms and unchanged from 0.405 to 0.398 ms. Pooled p95 intervals rose from 8.814 to 8.830 ms and 8.800 to 8.814 ms respectively. The pilot did not reliably improve pacing, so it remains outside the runtime.

Separate six-second unchanged-text traces showed p95 drawable-ready to submission of 154 versus 164 µs. Metal presentation p95 was 8.340 ms on both, with zero versus one interval above 12.5 ms. The delayed frame had already been submitted at 1125744.666932 seconds when a later acquisition blocked from 1125744.675357 to 1125744.691593. Its presentation at 1125744.707150 suggests downstream backpressure. One event cannot establish why the compositor waited.

## Reproduction

Run `python3 tools/ui-comparison/presentation/pilot/latencies.py` to summarize the archived JSONL and stderr logs. CPU is the median of per-launch CPU/update. Long intervals exceed 12.5 ms. Each single-window trace discards 70 initial submissions and matches the nearest preceding tick and completed acquisition. The baseline logged the tick immediately after requesting redraw and the pilot at callback entry. Logging affects timing. Metal presentedTime measures presentation, with no input-to-photon claim.

To repeat, use disposable copies of the pre-optimization source tree. Apply `git apply tools/ui-comparison/presentation/pilot/direct-wake.patch` to the candidate only. Build each with `cargo build --release --locked --manifest-path tools/ui-comparison/kui/Cargo.toml --bin probe-kui`. From tools/ui-comparison, use run.py’s run(name, scene, profile, 3, binary) with absolute binary paths and a fresh temporary profile for text and repeat. The initial order for each scene was ABBAABBA and the recheck used BAABBA, with A as baseline.

For diagnostic runs, also apply instrument.patch in both copies and rebuild. Run the same harness for six seconds on repeat, capturing stderr separately for each build. The patches target the native Metal path and keep all logging out of normal benchmark runs.
