# Kui runner architecture review

14 December 2026 · [PR 91 head, 35eff8ea](https://github.com/qxuken/kui/tree/35eff8ea32f97290c86f9d02bb577482e8f2d64b) · macOS on Apple M3 Pro

**Keep the platform hosts. Give each app run one owner for startup, queued work and teardown.** The shared crate knows how to load Lua and Kit, but the desktop CLI still defines much of what it means to run an app. The other hosts implement parts of the same behavior independently. The biggest risks are invisible errors, losing data between tasks and reporting success before work has completed.

Fix test error reporting and capture completion first so the regression suite can be trusted. Next address transaction ownership, channel lifetime, subprocess I/O and failed reloads. These are independent fixes. None requires a large refactor of Core or the renderer.

The [implementation measurements](runner-performance.md) track the fixes, release timings and regression checks against this baseline.

## Scope and evidence

This review covers source, Teal and packed entry, Lua and Kit startup, desktop windowed and headless execution, test driving, input, scheduling, effects, assets, rendering, capture, reload, shutdown and the shared mobile and web paths. CLI authoring commands, release signing, the platform IME implementations and GPU internals are outside the runtime review.

- **Reproduced** means a local process or a public Rust interface showed the behavior. **Inspection** denotes a path traced in source. **Design** denotes a recommendation.
- The locked debug suites passed 184 tests. The CLI had 67 unit tests, 82 run tests and 21 test-runner tests. The shared runner had 14 tests with the archive feature. Command used was `cargo test --locked -p kui-runner --features archive -p kui-cli -- --test-threads=4`.
- Additional probes used the built `kui` binary, real headless input and captures, and the shared Lua installation with Core. The web probes used native Rust with the browser's extension order. Browser scheduling, mobile and live desktop window behavior were inspected in source. No device or browser run is claimed. Measurements below are local debug baselines.

## Responsibilities

| Module | What works | What should change |
| --- | --- | --- |
| [CLI](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/main.rs) and [project](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/project.rs) | Select command, discover sources, read configuration and install desktop capabilities. Teal compilation stays at the source loader. | Return one resolved app description before opening a Lua state. A packed entry takes precedence over folder discovery. |
| [Shared runner](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-runner/src/lib.rs) | Archive, source loading and Kit registration already serve several hosts. | Own shared metadata, app-relative paths, initialization, Kit origin and portable module behavior. Move the shared args script here. Today `app.rs:11` includes it from the CLI, which itself depends on this crate. |
| [Lua extension](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-lua/src/lib.rs) and [Kit](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/addons/kit/lua/kit.lua) | Translate declarations into Core nodes, deliver events and supply components. | Give errors a path back to the host. Retain the app root through lowering. Declare Kit tokens before lowering the first app root. |
| [Desktop host](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs), [mobile](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-runner/src/embedded.rs) and [browser](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-web-lua/src/lib.rs) | Each host understands its loop, file access and platform capabilities. | Share when work becomes visible to a frame. Keep menus, browser persistence, device lifecycle and window policies local. |
| [RunContext](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/context.rs), [Shared](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/mod.rs), [Ops](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/ops.rs) | Run-wide resources, per-state mailboxes and operation IDs are useful distinctions. | Close the run explicitly. State shutdown must terminate the timers and workers it owns without shutting down sibling states. A queued item owns everything needed to deliver it. |
| [Native headless](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/headless.rs), [GUI](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/gui.rs) and [Core](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-core/src/runtime.rs) | Both native paths use the same frame builder. Replaying an unchanged view and settling layout are valid optimizations. | Keep one-time delivery outside a view that may run zero or two times. Capture completion belongs to the writer. |
| [Test session](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/testing/session.rs) | Exercises the actual app host with controlled time, fonts, input and effects. | Consume the same error and shutdown outcomes as production. Keep the test clock and recorder injectable. |

P1 denotes lost work, incorrect success or a failure to make progress. P2 denotes retained work or a narrower contract mismatch.

## Standards

These six findings concern the documented architecture. They overlap with the independent behavior checks below.

### S1 · P1 · A failed reload can publish new code

**Reproduced.** [ADR 0064 §9](adr/0064-the-kui-runner.md#L77) says “a load that fails keeps the old code”. Under `--headless --watch`, the running app replaced its entry with a new `update` followed by `error("reload failed")`. The error appeared, then a timed dispatch reached the replacement and exited 9. The original handler would have exited 0.

[Runner::reload](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L302) clears live modules and executes the candidate in the current globals before checking success. Initial source reads and `init` errors also fall outside the fallback path. Stage candidate callbacks and module state. Defer candidate-owned work until acceptance and explicitly define how the live model is preserved. Saving only a few global functions cannot undo mutations of shared tables or external I/O. Test failed entry, failed dependency, recovery and exactly one active subscription.

### S2 · P1 · SVG resolution depends on the launch directory

**Reproduced on desktop.** [ADR 0063 §9](adr/0063-an-svg-element.md#L89) requires a relative source to be “read from the script's folder”. A 64 × 64 red SVG rendered at pixel (30, 30) as `#ff0000` from the app folder and `#14161e` from its parent. The second run warned `svg-unreadable`. The app and asset were unchanged.

[Source construction](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-lua/src/lib.rs#L528) leaves the extension directory empty. [set_script_dir](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-lua/src/lib.rs#L2525) sets a registry key, while [SVG lowering](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-lua/src/lib.rs#L3149) reads a separate build directory. Use one root for all app assets. Test from an unrelated working directory and an extracted pack. **Inspection.** Check the mobile [font session](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/mobile_fonts.rs#L28) also installs a resolver or serves [pending requests](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-core/src/runtime/svg_node.rs#L480). Web already supplies an app-root resolver.

### S3 · P1 · Queued work has no common frame contract

[ADR 0064 §5](adr/0064-the-kui-runner.md#L59) promises delivery “before the next frame”. **Reproduced at the Lua interface.** An empty drain returned false. A subsequent view dispatched once. Zero messages were handled until a second drain. [app.lua](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-runner/src/app.lua#L5) only appends work. **Inspection.** [EmbeddedApp](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-runner/src/embedded.rs#L98) requests another frame based on the previous drain. A static mobile view can enqueue work and [park](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/mobile.rs#L451). The [browser](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-web-lua/web/web-app.js#L81) drains after drawing, so initial dispatch can miss the first view.

Drain before building. A transition from empty to pending must wake the host, including during view construction. Check again after the build and arrange one follow-up if work remains. Bound a turn by delivered work and reschedule the remainder. Test initialization, a settled static view, nested dispatch and return to idle. Preserve the documented short, non-yielding callbacks on packaged hosts.

### S4 · P2 · A valid pack can lose its entry

**Reproduced.** With a config containing name, ID and version, `kui run custom.lua --headless` and `kui pack custom.lua --format kui` exited 0. Running that archive exited 1 with “no app here”. [Packing](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/pack.rs#L296) records the chosen file. [Desktop launch](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/main.rs#L430) requires [folder discovery](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/project.rs#L182) to succeed before applying that choice. [Embedded launch](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-runner/src/embedded.rs#L116) reads it first.

Share resolved manifest data and entry selection across pack consumers as proposed in the [mobile support matrix](mobile-support-matrix.md#L23). Keep documented target-specific version and bytecode rules explicit. Test a non-default entry with no default file, a nested entry and a missing entry.

### S5 · P2 · Portable JSON and time change meaning

**Reproduced.** With the [packaged installer](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-runner/src/app.rs#L138), decoding JSON null produced `true, userdata`, `try_encode` was absent and `now()` was near zero. The desktop equivalents were `true, nil`, a function and epoch milliseconds. This affects conditionals and persisted timestamps. See the [JSON contract](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/README.md#L144) and [clock declaration](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/lua/runner_meta.lua#L224).

Reuse one JSON conversion and error convention. Supply a wall clock for persisted time, a monotonic clock for deadlines and the existing virtual clock for tests. Check JSON null, empty arrays, failed encoding and timestamps across restarts on each host.

### S6 · P2 · Cleanup depends on how the run ends

**Reproduced.** An app creating a temporary directory and exiting after 300 ms cleaned it up normally and left it behind with `--watch`. The [watch thread](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L112) holds the app indefinitely. [RunContext cleanup](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/context.rs#L236) relies on drop. An entry calling `kui.exit(7)` returned 7 without calling `on_exit`. The same exit from a timer called it once. [Early return](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/main.rs#L500) bypasses the host.

Create the run owner before entry evaluation. Give it an idempotent close path on early exit, failed launch, normal close and test teardown. Let a loaded app save once, stop producers, cancel and join owned work, then release files. Keep retained resources. Cover the [temporary resource contract](adr/0072-a-test-runner-for-kui-apps.md#L127) and [exit contract](adr/0064-the-kui-runner.md#L125).

## Spec

The behavior pass independently confirmed the failures in S1, S3, S5 and S6. It also found the following seven gaps. Each heading groups related failures that share an owner and regression test surface.

### B1 · P1 · A worker message can lose its data before delivery

**Reproduced in both directions.** [ADR 0065 §5](adr/0065-a-data-channel.md#L70) says “a handle a worker's state made resolves in any other”. A one-shot worker dispatched a table containing a channel and returned. With the app waiting 300 ms before draining, the message arrived with `rows == nil`. Sending the same kind of table to a sleeping worker and collecting the sender's Lua heap twice also produced nil.

[Worker send](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/worker.rs#L81) converts userdata to handles. The [inbox](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/ops.rs#L22) keeps the value alone. [Conversion back](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-channel/src/lua.rs#L369) returns nil when the last owner has gone. Carry strong references to the exact channel revisions inside each queued message until conversion or cancellation. Keep rows shared. Test nested lists, sender exit, collection, publishing a later revision, and release on dropped messages.

### B2 · P1 · A click can fail inside a passing test

**Reproduced.** A button sent `{kind="go"}` to an update function that raised `bad-handler`. The case using `t.click("Go")` reported **1 passed, 0 failed** and exit 0. The exception was in the captured log. The same case using `t.dispatch({kind="go"})` failed and exited 1. [ADR 0072 §1](adr/0072-a-test-runner-for-kui-apps.md#L35) requires a nonzero exit on failure.

[LuaExtension::on_event](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-lua/src/lib.rs#L847) prints the error and returns no events. [AppSession](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/testing/session.rs#L155) checks warnings and shared errors. Separately, [worker_exit](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/lua/runtime.lua#L244) ignores a failed `pcall`. A throwing exit handler continued to a timer and returned 0. Route all three paths to a structured run error with origin and action. Test a click, direct dispatch, worker exit and a failing return conversion. Preserve the interactive overlay and make headless failures visible to automation.

### B3 · P1 · Captures can report success without a file

**Reproduced.** [CLI capture](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/README.md#L67) promises to write a frame. An unsupported extension, a PNG under a regular file used as a parent, and a GIF at the same invalid destination all printed “wrote” and exited 0. No file existed. A normal PNG succeeded. Both `--after NaN` and a positive delay with a fixed capture clock exceeded a 2.5 s timeout.

[Shot](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L502) guesses still completion from view calls and accepts any recording callback. The [writer](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/capture.rs#L714) already distinguishes failure. Use an identified completion event for both formats, inspect phase and error, and exit nonzero on failure. Validate finite delays, require a capture target for recording and reject incompatible clock options. Test retrying a layout, a failed writer, a valid picture and a recording that finishes asynchronously.

### B4 · P1 · Process input can block output indefinitely

**Reproduced.** `kui.process.run("/bin/cat", {}, {stdin=...})` echoed 1 KiB in a process that took about 10 ms. A 1 MiB echo exceeded a two-second timeout. [The implementation](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/process.rs#L397) writes all input before draining output and discards the write result. Both pipes can fill, leaving neither endpoint able to proceed. This defeats [ADR 0064 §4](adr/0064-the-kui-runner.md#L49) even when a Lua task yields.

Drain stdout and stderr while feeding stdin. Close input on completion, reap the child on every path and define how a short write is reported. Exercise large simultaneous streams, early child exit and cancellation with a finite test timeout.

### B5 · P2 · A stopped worker leaves resources alive

**Reproduced.** [ADR 0064 §7](adr/0064-the-kui-runner.md#L68) describes worker termination. Each short-lived worker slept 5 ms and returned. I sampled the live threads after the app had received all exits.

| Completed workers | 0 | 12 | 24 |
| --- | ---: | ---: | ---: |
| Live process threads | 6 | 18 | 30 |

All 12 worker objects in a separate weak-value table remained after two collections. Cancelling 128 one-minute timers left 128 pending waits and all 128 captured objects live immediately after collection. Cancellation currently suppresses the callback until the deadline. It does not release the wait.

[Timers](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/timer.rs#L58) wait forever on a separate condition variable. [Worker shutdown](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/worker.rs#L189) closes the mailbox alone. The [Lua registry](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/lua/runtime.lua#L244) keeps each finished worker. Give the clock a stop predicate and join handle, unregister workers after terminal delivery and cancel timer waits by ID. Test that threads settle near baseline, unreachable callbacks collect, and cancellation racing a deadline runs at most once.

### B6 · P2 · Collected HTTP clients remain owned by the run

**Reproduced with no network traffic.** The [client contract](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/README.md#L365) promises release after outstanding operations finish. The [creation path](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/http.rs#L825) pushes a strong reference into [RunContext](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/context.rs#L119). Only teardown drains the list.

| Temporary clients created | 0 | 128 | 256 | 384 |
| --- | ---: | ---: | ---: | ---: |
| Process RSS, KiB | 16,752 | 28,128 | 38,336 | 48,640 |
| Same options without creating clients, KiB | 16,768 | 17,712 | 17,712 | 17,712 |

The synthetic workload used one 64 KiB header per client to make ownership visible. Lua heap readings after full collections stayed near 210 KiB. RSS includes allocator behavior. The ownership path explains why native options survive. Track live clients weakly for shutdown, prune dead registrations and let outstanding requests own their pools. Test collection with an idle client and with an in-flight request.

### B7 · P2 · The tutorial promises an asynchronous write

**Inspection.** [The tutorial](book/src/runner.md#L196) says the task yields while the runner writes. [Spawn](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/lua/runtime.lua#L69) starts immediately and [file writes](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/fs.rs#L49) are synchronous, consistent with [ADR 0064](adr/0064-the-kui-runner.md#L57). Correct the example. A large save needs an explicitly asynchronous operation or a worker. Keep synchronous local calls predictable.

## Additional correctness findings

### A1 · P1 · SQLite serializes statements but loses transaction ownership

**Reproduced.** The [Lua transaction wrapper](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/lua/runtime.lua#L554) sends BEGIN, callback statements and COMMIT separately to the [database thread](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/sqlite.rs#L143). Each wait can yield. Two distinct failures need tests.

1. Task A began a transaction and yielded. Task B, using the same handle, inserted a row and received `changes = 1`. A raised and rolled back. The final count was **0**. B received success for a write that disappeared.
2. A deferred foreign key failed at COMMIT. The call returned `constraint`, the invalid row remained visible, and the next BEGIN failed with “cannot start a transaction within a transaction”.

Give the connection a transaction owner spanning the callback's waits. Reject another task's access with a defined busy result or defer it without blocking the owning coroutine. Roll back on failed commit and callback failure. Surface rollback failure and retire an unusable connection. Verify another task cannot receive a misleading success and the next transaction starts cleanly.

### A2 · P2 · The initial Kit palette depends on host and registration order

**Reproduced at the Core interface.** Two frames with the [browser host's empty view](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-web-lua/src/lib.rs#L27), Kit mounted before the app and only `bg="$kitPanel"` in the app produced zero quads, no declared Kit tokens and an initial `unknown-token` warning. Seeding `kit/settings` produced one quad on each frame and no warning. [Desktop](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L484) assumes Kit is origin 2. [Embedded](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-runner/src/embedded.rs#L84) stores the actual registration result. Share the latter behavior. Test the first frame with only a palette reference, both registration orders and a second window.

### A3 · P2 · A blocked waiter can miss shutdown

**Inspection.** [Ops::wait_idle and block_on](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/ops.rs#L87) check closed or active under the inbox lock. Close and background completion update those predicates and notify without synchronizing with that lock. A notification between the last check and sleeping can leave a wait parked or consuming the full teardown timeout. Update predicates using the same mutex as the wait, then notify. Use a barrier-controlled shutdown test.

### A4 · P2 · Dismissing 20 errors hides future errors

**Inspection.** [The error queue](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/mod.rs#L121) caps its length at 20. [Dismiss](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L574) stores that length. Once 20 have been dismissed, replacing one leaves the length at 20 and [the overlay](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L408) sees zero new messages. Use a monotonic sequence independent of retained history. Verify error 21 appears after dismissing 20.

## Frame and performance review

**Design.** [Core::build_settled](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-core/src/runtime.rs#L2322) explicitly allows a second view call. [Native replay](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/gui.rs#L4160) can skip it. The desktop [view](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L491) still runs reload, inbox delivery, shot progression and exit decisions. A wake may also [drain the same inbox](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L470). The second drain can pick up real arrivals. Removing it blindly risks adding latency. Separate work required once per turn from declarations required on each layout pass.

```text
input or wake
  route messages and service ready operations promptly
  mark changed roots and pending work
before_frame
  accept a reload, drain remaining work, establish the frame clock
  decide whether the current view can replay
build
  replay or declare UI, retry once if layout requires it
after_frame
  deliver pending events, handle captures and window commands
  schedule remaining work or park until the next deadline
close
  stop accepting work, finish app callbacks, cancel and join, release files
```

Use the existing [GUI](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/gui.rs#L2701), [headless](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-native/src/headless.rs#L678) and [web](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-web/src/lib.rs#L308) pre-frame hooks. Verify a wake with no inbox, simultaneous input and reply, an animation replay, a forced second layout, a delayed capture and an idle app. Count callback invocations, view builds, wake requests and frames per completed operation. A settled retry must not advance the clock, deliver an event twice or count as a second presented frame.

### Measured optimization candidate

[Task resumption](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/lua/runtime.lua#L48) constructs a string identity and argument table before [recording](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/lua/record.lua#L3) checks whether a journal exists. In an isolated Lua probe inside the same debug CLI, I ran the existing task step and a copy checking the existing recording flag before building that payload. Recording was off. Each block used one warmup per version and 20 alternating pairs of 10,000 immediately completing tasks.

| Lua collection | Current median | Guarded median | Paired median change | Faster |
| --- | ---: | ---: | ---: | ---: |
| Enabled | 7.85 ms | 4.48 ms | −3.31 ms | 20/20 |
| Paused during each batch | 6.95 ms | 3.71 ms | −3.08 ms | 20/20 |

With collection paused the Lua heap grew by 11,952 versus 9,766 KiB per batch. The heap delta measures temporary work. Retained memory needs a separate measurement after collection. Check the guard in release builds with real waiting tasks, recording on and off, and event-log equivalence before shipping. No production optimization was applied.

### Other opportunities to measure

- [Desktop drain](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/mod.rs#L643) resolves several Lua functions on every call, even for an empty inbox. Count empty drains and Lua crossings before caching anything. A safe fast path must account for Lua-local dispatch and reload replacing functions.
- [Background operations](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/ops.rs#L210) start a thread per job. Track active jobs, queueing latency, peak threads and cancellation under bursts. Keep blocking stream readers independent of the work that lets them finish. A single bounded pool for all operations can deadlock.
- [The watcher](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/host.rs#L112) walks and sorts the project every 200 ms. Measure idle CPU and file visits in a large app with generated outputs. Filter before descending and consider native change notifications if scanning dominates. Keep polling as a fallback.
- [SQLite](https://github.com/qxuken/kui/blob/35eff8ea32f97290c86f9d02bb577482e8f2d64b/crates/kui-cli/src/modules/sqlite.rs#L202) wakes once per 20 ms timeout on an idle connection. An explicit stop message would let the thread block between jobs. Verify prompt shutdown and interrupted queries first.

## Recommended implementation order

| Order | Work | Acceptance check |
| --- | --- | --- |
| 1 | Propagate callback failures and use actual capture completions. | A failed click, dispatch, worker handler or write returns a failing result. Successful screenshots remain pixel-identical. |
| 2 | Protect transactions and queued channel revisions. Drain subprocess pipes concurrently. | No false success after rollback, no nil rows after collection, and a large echo completes. |
| 3 | Give runs and worker states deterministic shutdown. Fix wake predicates, timer cancellation, client ownership and error history. | Thread count settles, old objects collect, latest errors display, temporary files disappear and exit hooks run once. |
| 4 | Stage reloads and share resolved entry, asset roots and portable module behavior. | Failed saves preserve the old model and callbacks. Source and pack work from different directories. JSON and timestamp fixtures agree. |
| 5 | Align Kit initialization and delivery across hosts. Separate frame work from repeated view declarations. | Static views wake when they enqueue work, first-frame palette resolves, retries preserve event counts, idle loops park. |
| 6 | Gate recording payloads, then profile empty drains, background work and idle polling. | Recheck release CPU, memory, p50/p95 frame time, wake counts and recorded output with the same fixtures. |

The standards pass found six groups, with failed reload publication among the P1 issues. The spec pass confirmed four of those groups and added seven, including UI tests that pass after a handler error. The additional probes and inspection identify four more issues, led by transaction ownership.
