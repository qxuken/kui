# Kui runner measurements

14 December 2026 · Apple M3 Pro · macOS · [architecture review](runner-architecture-review.md)

The comparison starts at `a99c16b3`, the documentation-only commit above the startup MR. Both binaries use the locked workspace, release optimization, LTO disabled and 16 codegen units. Times are local wall-clock measurements. The last column compares medians. Lower is better.

| Work | Before p50 | After p50 | Before p95 | After p95 | Change |
| --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 completed tasks, GC enabled | 6.572 ms | 3.576 ms | 6.903 ms | 3.683 ms | -45.6% |
| 10,000 completed tasks, GC paused | 5.939 ms | 2.958 ms | 6.188 ms | 3.201 ms | -50.2% |
| 10,000 local messages | 1.225 ms | 1.234 ms | 1.265 ms | 1.289 ms | +0.7% |
| 1,000 sleeping tasks and dispatches | 2.277 ms | 1.133 ms | 2.378 ms | 1.208 ms | -50.2% |
| 32 sleeping tasks with recording | 4.118 ms | 3.163 ms | 4.277 ms | 3.517 ms | -23.2% |
| 10,000 empty drains | 3.088 ms | 0.122 ms | 3.167 ms | 0.128 ms | -96.1% |
| Frame with one message | 12.000 µs | 11.750 µs | 14.875 µs | 14.459 µs | -2.1% |
| Forced frame with no message | 9.084 µs | 8.625 µs | 9.833 µs | 9.375 µs | -5.1% |
| Watcher scan, 2,000 excluded files | 3.726 ms | 0.022 ms | 4.642 ms | 0.030 ms | -99.4% |

Local dispatch was 0.7% slower in this sample. A separate check used 40 alternating process pairs, taking the median of 11 warmed batches in each process. Dispatch went from 1.222 to 1.212 ms and was faster in 24 pairs. The direction changed, so treat this path as flat.

## What changed

- With the collector paused, 10,000 tasks allocated 11,951.6 KiB before and 9,765.7 KiB after. With normal collection, the sample taken immediately after a batch fluctuated with the last collection and rose from 46.6 to 296.0 KiB. After two full collections a separate 10,000-task run retained 0.125 KiB on each build.
- In the 1,000-task timer burst, median host wake calls fell from 1000 to 1. Each side took a median of one drain turn. A blocked caller still gets a notification for each answer. No Lua function lookup runs on an empty desktop drain.
- The first recording pass went from 4.07 to 4.20 ms. Serializing each journal line before writing removed that slowdown. Four pairs of 2,016 events matched in order, including the task and operation relationships, after normalizing coroutine addresses within each batch.
- For 256 concurrent single-file reads, median enqueue time went from 3.57 to 0.36 ms and completion from 4.37 to 1.37 ms. The highest sampled process thread counts were 55 and 10. Sampling can miss short bursts. At most four threads per run handle bulk reads and directory walks. Process streams, network requests and SQLite use independent execution.
- The watcher skips whole excluded subtrees before descent. Both versions selected one source file. The 200 ms polling interval remains. SQLite connections now block on their queue until a job, disconnect or shutdown, eliminating the 20 ms idle timeout. Idle workers also wait without a polling deadline.

## Lifetime and correctness probes

These are local debug runs using the review fixtures. RSS includes allocator caching. The client fixture creates three batches of 128 clients with a 64 KiB header each, performs no network requests and collects Lua twice after each batch.

| Probe | Before | After |
| --- | --- | --- |
| Live threads after 0 / 12 / 24 short workers | 6 / 18 / 30 | 6 / 6 / 6 |
| Reachable workers after 12 exits and two collections | 12 | 0 |
| Callback captures / pending waits after 128 timer cancellations | 128 / 128 | 0 / 0 |
| Client RSS at 0 / 128 / 256 / 384 clients, KiB | 16,752 / 28,128 / 38,336 / 48,640 | 17,008 / 18,880 / 18,880 / 18,880 |
| Control RSS at 0 / 384, KiB | 16,768 / 17,712 | 17,008 / 18,256 |
| 1 MiB round trip through `/bin/cat` | exceeded 2 s | 0.03 s, all bytes |
| Relative SVG from the parent folder at (30, 30) | #14161e | #ff0000 |
| Failed still and recording writes | exit 0 | exit 1 |

A fixed-time release capture at 128 × 128 produced identical PNGs twice per build. All four files were 1,333 bytes with SHA-256 `817e14c6b8c182aae717a18c06f49218872ab1aa4df5a1bd3f41e7dfabba82e3`.

## How to repeat the comparison

The evidence archive includes the fixture sources, raw samples, normalized comparison script, logs and patch. Use `paired.py` with the two CLI binaries and two instrumented test binaries produced by `buildbench`. Instrumentation is confined to disposable copies of the checkout.

1. Alternate the order of the two release CLIs over 20 pairs for each GC setting. Discard the first of three batches per process, then use the median of the remaining two. The dispatch check verifies every message arrived.
2. Run four alternating pairs of the host probes, with one warmup and 20 measured iterations per process. Real timer completions use `kui.sleep(0)`. Recording writes a real JSONL journal. For file reads, use ten batches after one warmup and compare the median of the four per-process medians.
3. Drive a 200 × 100 headless app with an explicit 60 Hz clock and alternate one dispatch with a forced unchanged frame. Discard 50 warmup frames per process, then collect 2,000 observations of each kind across four pairs. Report nearest-rank p95. These measure CPU-side headless frame handling. They do not measure display pacing or GPU presentation.
4. Use `cargo test --locked -p kui-runner --features archive -p kui-cli -p kui-lua -p kui-native -- --test-threads=4` for regression coverage. The first mobile and WASI checks used cross-compilation. The final host validation below covers runtime behavior.


## Desktop follow-up · 15 December 2026

Repeated the same comparison from `a99c16b3` after the four interface changes and the desktop entry point. The archive labels the initial samples `validated` and this run `desktop`. Both use the release runner. The installer packaging and Finder checks are separate from these CPU benchmarks.

| Work | Before p50 | After p50 | Before p95 | After p95 | Change |
| --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 completed tasks, GC enabled | 6.549 ms | 3.397 ms | 6.774 ms | 3.491 ms | -48.1% |
| 10,000 completed tasks, GC paused | 5.791 ms | 2.830 ms | 6.329 ms | 3.030 ms | -51.1% |
| 10,000 local messages | 1.216 ms | 1.198 ms | 1.304 ms | 1.239 ms | -1.5% |
| 1,000 sleeping tasks and dispatches | 2.309 ms | 1.134 ms | 2.450 ms | 1.193 ms | -50.9% |
| 32 sleeping tasks with recording | 4.288 ms | 3.158 ms | 4.704 ms | 3.445 ms | -26.4% |
| 10,000 empty drains | 3.166 ms | 0.115 ms | 3.282 ms | 0.131 ms | -96.4% |
| Frame with one message | 11.250 µs | 11.584 µs | 15.125 µs | 14.333 µs | +3.0% |
| Forced frame with no message | 8.500 µs | 8.584 µs | 9.958 µs | 9.292 µs | +1.0% |
| Watcher scan, 2,000 excluded files | 4.040 ms | 0.022 ms | 4.897 ms | 0.035 ms | -99.4% |

The four-pair frame sample was slower at the median for both frame types. A focused repeat used 24 alternating pairs and 12,000 samples per frame type per build (`framecheck.py`).

| Headless frame | Before p50 | After p50 | Before p95 | After p95 | Faster pairs by median |
| --- | ---: | ---: | ---: | ---: | ---: |
| One message | 11.750 µs | 11.584 µs | 14.916 µs | 14.667 µs | 13/24 |
| No message | 9.084 µs | 8.625 µs | 9.958 µs | 9.416 µs | 24/24 |

The one-message result varies with the process. There is no clear regression or gain there. An independent 40-pair dispatch check moved from 1.173 to 1.177 ms (+0.34%). The median wake count for 1,000 waits stayed at one. All four 2,016-event comparisons and all four fixed-time PNGs matched again.

At 860 × 650 the test inspector's image height went from 83 px to 169 px after the initial pass and 209 px after simplifying the controls. At 480 × 420 trace filters collapse into one row. The app confirmation and keyboard help fit at this size. Presenter captures use a simulated presenter window.

### Desktop interaction checks

At 860 × 650, the selected action ends at x = 217. The resting scrollbar moved from x = 212–215 to x = 224–227, leaving 6 px clear without narrowing the card. At 480 × 420, the Frames table shows frame, work, build, layout, render and verdict without horizontal scrolling. The Detail pane still includes the causes and phase timings. The interaction tests cover filtering, resize, span selection, keyboard search and leaving Latest mode.

Local optimized builds of 0.1.0-alpha.89 used 16 codegen units with LTO disabled. Sizes refer to the compressed installers.

| Target | Bytes | Local checks |
| --- | ---: | --- |
| Apple silicon | 15,933,044 | Ad hoc signature, DMG verification, both file handlers, cold and warm trace opens |
| Windows x64 | 10,698,635 | Cross-compiled PE, GUI subsystem, NSIS installer compilation |
| Linux arm64 | 19,242,332 | Debian container install, version, both MIME handlers and uninstall |
| Linux x64 | 19,669,208 | Same checks with the x64 executable on the arm64 host |

The Windows installer still needs the native release-runner check. Developer ID signing and notarization run in the macOS release workflow.

### Final review and host validation

The focused runner, CLI, Lua and native suites passed 769 tests with 9 ignored. The review added coverage for a 100,002-message dispatch chain, worker message failures, virtual deadlines and port reuse after shutdown. The reload test also checks protected metatable replacement, mutation of the original metatable and a rejected send to an existing worker.

The first bounded desktop drain updated its cursor on each delivery. On 40 alternating pairs that cost 1.273 ms per 10,000 local messages versus 1.174 ms for the previous desktop build (+8.5%). Advancing by batch instead took 1.092 ms versus 1.171 ms in a fresh 40-pair run (−6.8%, faster in 38 pairs). Each observation is the median of 11 warmed batches with the collector enabled. Each turn allows 16,384 deliveries. A 40,000-message test verifies that delivered payloads can be collected before the backlog clears and new messages stay behind the original batch.

The same Lua entry ran through the embedded mobile host and the packed browser runner. Initialization dispatched 1. The first static view spawned a task that dispatched 2 and 1,200 single increments. Handling 2 dispatched 4. The required total of 1,207 crosses multiple 512-message batches without user input. After settling, a tap scheduled another task adding 10,000. Relaunching the app started fresh. The entry also checked JSON null, empty lists, failed cyclic encoding and an epoch timestamp.

| Host | Renderer or device | Start | Tap | Relaunch |
| --- | --- | ---: | ---: | ---: |
| iOS 27.2 | iPhone 17 Simulator | 1,207 | 11,207 | 1,207 |
| Android API 35 | arm64 emulator | 1,207 | 11,207 | 1,207 |
| Chromium 151 | Canvas 2D | 1,207 | 11,207 | 1,207 |
| Firefox 153 | Canvas 2D | 1,207 | 11,207 | 1,207 |
| WebKit 26.5 | kui-wgpu | 1,207 | 11,207 | 1,207 |

The native editing probes also passed on both virtual devices. These runs exercise scheduling, editing and relaunch behavior. Physical-device frame pacing, thermals and input latency were outside the checks.
