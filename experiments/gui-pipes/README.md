# GUI pipes · a held-out consumer

Try [Pulse](../pulse/README.md) to monitor file size directly in Kui. See [the network watch](NETWORK.md) for the shared specimen pipeline over loopback TLS with independent native readers.

[Networking proposal](../../docs/kui-networking.md) · [Local watch counterexample](watch_model_test.lua) · [Experiment notes](../../docs/kui-networking-evidence.md)

**Latest experiment** · [Trusted transforms in a shared runtime](SHARED.md)

**Previous experiment** · [Native fan-out, latency and memory](NATIVE.md)

**Previous experiment** · [Create new rows and replace data polling with notifications](TRANSFORMS.md).

**Follow-up** · [Derived selections, independent producer and consumer, costs and review](DERIVED.md). This page records the first experiment at 1a6aeae2.

**Verdict.** A useful result emerged from combining existing pieces. A chart selection became input to a sample planner its author chose independently. The planner worked against the frozen interface on the first integration. A second chart could also consume the saved selection and produce another usable selection. This supports a small local library experiment. It does **not** establish a general app platform.

## Try the running example

Use a release Kui runner built from this prototype branch, Python 3 and a trusted local panel. Commands run from the repository root. This experiment used macOS. Persistent writers use POSIX file locking.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release -p kui-cli
python3 -B experiments/gui-pipes/run.py --consumer experiments/gui-pipes/holdout/panel.lua --workspace target/gui-pipes-demo
```

1. Put the Activity and Pack windows side by side. Follow 8 sends the newest eight visible events. Pick 100% in Pack to step through them. Try 25% to plan a smaller sample.
2. Click a bar or an event. The chart pins the window and toggles that event. The planner recomputes. Clear sends an empty set. Use Follow 8 to release the pin.
3. Save copy while some rows are selected. Stop selection, then Recall. Recall loads only the saved rows, so subsequent choices can narrow that copy. Follow 8 returns to live data. Close both windows to stop the launcher.
4. Reopen the same copy with no live processes required. The inspector is the default consumer.

```sh
python3 -B experiments/gui-pipes/run.py --input saved --workspace target/gui-pipes-demo
```

Append `--also experiments/gui-pipes/inspect.lua` to the first command for two readers of one publication. Use `--show-harbor` to operate the original console. Try opening files for unmeasured events. Use `--input source` to bypass the chart. `--shot-dir DIR` writes native frames and exits.

One workspace has one replaceable copy under `.kui-gui-pipes/selection.json`. Without a workspace the copy lasts only until the launcher exits. A saved reader takes one snapshot. The demo path under target is disposable. This is ordinary local data. Stop ends future selection delivery. Copies already read cannot be withdrawn. Use only modules you trust with your account's file access.

## What crossed the boundary

```text
Harbor + local connector ── occurrences ──▶ chart + selection ── occurrences ──┬─▶ inspector
                                                        │                   └─▶ sample planner
                                                        └─ save → recall → chart → inspector
```

The launcher stages the [original Harbor](../../addons/kit/samples/server-console/main.lua) unchanged. A [source adapter](source.lua) wraps its lifecycle, seeds 18 real scans and observes the newest 32 events. Startup observations tie. Time is first observation in whole seconds, clamped against clock rollback. Harbor exposes a time of day without a date. The adapter extracts bytes from the trailing READ label. A format change can make costs unknown. That fragile knowledge lives in one connector.

The [contract](CONTRACT.md) is a bounded replacement value. Identity includes issuer, dataset, epoch and opaque row ID. UTC milliseconds then bytewise ID determine order. Missing bytes differ from zero. A projection preserves order, identities and partial coverage, records its input revision and issues its own revision. The last eight selected from a tail say nothing about rows outside that tail. A pin keeps a copy through eviction. It never silently expands. The [brush](brush.lua) has no destination-specific branches.

Kui runs one native process per participant. The [bridge](bridge.lua) uses local atomic replacement and the runner's own JSON encoding. Each process has its own model. The first experiment polled every 120 ms at the chart and 150 ms at live readers. The later polling baseline checks every 25 ms. The [current macOS default](NATIVE.md) uses shared Darwin notifications with no Python watcher children. Use `--delivery events` for the old kqueue helpers or `--delivery poll` for the 25 ms fallback. Changes can coalesce. The original two stages could add roughly 270 ms of polling delay plus scheduling and rendering. That is a budget estimate. We did not measure input-to-display latency. A heartbeat older than three whole seconds or in the future is offline. A stopped stream, incompatible input and an empty selection have different outcomes. This spool cannot deliver an audit log or act as an authority boundary.

## What was frozen

| Git revision | Evidence |
|---|---|
| `a9661e1f` | Contract, SDK, connector, chart, brush, inspector, host, launcher and initial fixtures frozen before choosing the consumer. |
| `26bd7e2d` | The fresh builder recorded the [task and falsifiers](holdout/TASK.md) before implementing it. The brief excluded familiar destinations. |
| `5a9ef949` and `775d35c5` | Only the holdout directory changed. The builder reported consulting just the public contract and validator for implementation. It used the public launcher for native screenshots. |
| `6caa0f89` | Added only the integration harness. A clean archive of the preceding implementation with this harness passed all 11 initial native checks. |
| `8748e7e9` | Post-challenge internal repairs, additional routes and tests. No edits to the public contract, planner, original Harbor, Kit or Kui viewer. See the [review ledger](REVIEW.md). |

The release executable used for the archive replay had SHA-256 `cc2da62df5744b1c2cf78715033070a41ddaae5e55a3840d9514d04a7f5126b7`. To audit the handoff, run `git diff --name-only a9661e1f 775d35c5`. To repeat the original integration, use a disposable checkout of `6caa0f89` with that runner at `target/release/kui` and run its check.py. Its original three-second freshness assumption can affect slow test machines. The revised harness refreshes live fixtures explicitly.

## Results and counterexamples

* **One unforeseen task.** The [117-line panel](holdout/panel.lua) maximizes category diversity under a share of known bytes, then count, then minimizes cost, then favors input order. It preserves the focused ID if still picked. With a seeded eight-row cut, 50% picked five rows costing 564 of 572 B. Direct input gave 12 picks at 1,354 of 1,424 B, with one unknown. These are example frames. The plan assumes additive costs. Repeated file reads may double count the same data. The panel does no transfer.
* **A weak real-world signal.** Only READ has a measured cost in Harbor. Diversity on this feed is trivial. Neutral fixtures tested multiple categories, unknowns and free items. All 1,255 small budget cases matched exhaustive subset search.
* **Order and closure.** The final 15 native tests include a click removing ID 38. Both readers exposed IDs 31 through 37 in order via their rendered node text. At 100% Next wrapped to 31. With the original streams deleted and the saved timestamp aged, another chart removed 36 and Inspector showed 31, 32, 33, 34, 35, 37. The original seven remained available. Coverage and ancestry survived.
* **Live failure.** Four simultaneous headless Kui processes agreed across live changes, pin, forced Harbor death, offline Follow, recall, empty selection and explicit stop. The test wraps the apps with command and observation hooks. It checks model agreement separately from native action and layout tests.
* **Where composition stops.** In the first experiment the planner received rows and emitted UI. The follow-up added an optional output hook for its picks. Chart-to-chart works because the chart also implements a publisher. This matters more than adding another widget. The next falsifier is a second independent producer and a planner that publishes its chosen IDs through a generic projection, then a third party consuming that result with no new conventions. Reject the extension if it needs producer-specific fields, silent scope expansion or planner logic in the host.

The broader [Trial B](../../docs/kui-composition-trials.md) remains open. There was one producer, one host implementation and one held-out consumer. No grants, protected replay, independently developed producer, remote protocol, browser comparison, usability cohort, assistive-technology sign-off or measured performance advantage. A typed file and a small runner may explain the entire win. Keep the abstraction optional.

## Reproduce the checks

From this directory use Lua 5.4 or newer and the release runner.

```sh
lua test.lua
lua holdout/test.lua
python3 -B check.py
python3 -B concurrent.py
```
