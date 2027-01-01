# From GUI pipes to an opt-in watch preview

**Historical size comparison.** These measurements used the separate 12-file branch `prototype/watch-preview` at `dced796f`, based directly on main `8ee86f61`. It contains the [Pulse app](../pulse/README.md), the watch transport, the link simulator, the runner hook and tests. It excludes the document server, drawing stream, worker experiments and Python launcher. The current checkout contains the larger experiment including multiplexing. Follow the [current build and run instructions](../watch-mux/README.md) here. The size results below apply only to that earlier split.

The release executable on this arm64 Mac was 38,712,880 bytes with the default features and 39,821,600 with the preview. Enabling it added **1,108,720 bytes**, about 1.06 MiB or 2.86%. A runner built with the feature required a local marker before the watch API appeared. A default build ignored the marker. The preview is private to trusted apps.

## What changed through the trials

1. Rebased the 48 research commits onto alpha.95. Preserved the new gallery topic argument, server and viewer commands, and updated the internal document crate lock entry. A stale simulator path broke the document integration build after extraction. The test and observation harness now use the shared source. The latter compiled its SQLite helper again.
2. Replaced the Rust occurrence types with bounded opaque data, a version tag and an explicit app codec. [Occurrence tuples](occurrence_wire.lua) still preserve identity, absent costs and zero. Each validated replacement is encoded once at the source before fan-out. TLS framing and copying remain per reader. Existing providers, transformation modules, planner and inspector did not change.
3. Extracted [session handling](../pulse/session.lua) from the planner adapter. [Pulse](../pulse/main.lua) uses a single MessagePack integer to track file size. No occurrence fields or dummy rows appear in its code. One user action replaces a source, then a separate approval starts a child publisher. Replacing the child rotates its epoch, credential, certificate and address. The viewer gets its initial offer over an inherited pipe. No temporary grant file, Python supervisor or transferred Lua is needed. The GUI pipes staging harness still writes bootstrap files in its private workspace.
4. Added an independent control connection. A blocked credit can no longer hide a terminal denial behind the next request. Each binding has its own registration. A terminal response wins over unconsumed data. The controller cannot renew a data lease. Stop still retires the binding locally first. Confirmations of equal bytes renew authority without adding chart points.
5. Extracted the smaller branch and built it with the feature off and on. The release native test drove a real child through zero-length input, growth, truncation, unchanged renewals, a simulated file drop, stale responses, Stop, child death, restart and deletion. The OS picker was exercised as a headless cancellation. Physical drag and file selection on desktop remain manual checks.

## Withdrawal under backpressure

[Fault injection](control_test.py) leaves the data thread waiting for an acknowledgement after the first delivery. Lua continues to run. After 200 ms the harness requests revocation, then measures wall time until the reader logs a terminal state. It includes the publisher's 20 ms sampling schedule, the harness's 20 ms checks and link delay. This is a model invalidation measurement. A blocked renderer could continue showing the prior frame.

| Link | Data only, final trial | Independent control, five final trials |
|---|---:|---:|
| Local | 4,775 ms to lease expiry | 22–46 ms to denial |
| Poor | 4,605 ms to lease expiry | 94–103 ms to denial |

With control running and **no revocation**, a stalled data reader still expired after 4,604 ms from the harness trigger. Thus control traffic alone did not keep the data alive. The [initial run](watch-control.jsonl) and [final run](watch-control-final.jsonl) cover two passes. A separate [Rust test](../../crates/kui-cli/src/modules/watch/tests.rs) leaves a data response in the inbox and verifies that denial replaces it before Lua reads it.

A disconnected, sleeping or suspended client cannot receive a remote signal immediately. [The process tests](network_test.py) stop an entire reader, revoke it while the sibling keeps receiving, then check expiry and denial on resume. They also stop the server, test a silent partition, switch source identities under a pass-through mapper and kill a sibling process. These are distinct from withholding one data acknowledgement.

## What the second connection costs

Release builds on an Apple M3 Pro. Each cell gives data only → data plus control. Ranges span the [paired](watch-quiet.jsonl) and [reversed](watch-quiet-reverse.jsonl) runs after compilation. CPU sums all native participants as a percentage of one logical core. Footprint is a snapshot of their summed physical footprints. The [measurement harness](network_cost.py) records latency from sampling through native Lua projection, before paint. Age is time since the latest received publication was sampled, evaluated every millisecond including the trailing interval. The table gives the largest individual reader p95 age. Counts sum both runs.

| Workload | Received / possible | Footprint MiB | CPU % | Delivery p95 ms | Worst age p95 ms |
|---|---|---|---|---|---|
| 1 local archive, 50 ms | 148/148 → 148/148 | 17.5–17.6 → 18.5 | 3.3–6.6 → 5.8–7.9 | 1.3–2.8 → 2.1–3.2 | 52–53 → 53 |
| 8 local capture readers, 50 ms | 1,184/1,184 → 1,192/1,192 | 105.7–105.8 → 113.0–113.8 | 46.8–49.4 → 47.5–54.1 | 5.2–5.9 → 5.1–6.3 | 54 → 54 |
| 8 poor capture readers, 50 ms | 304/1,488 → 304/1,480 | 91.7–91.8 → 99.4–99.9 | 8.4–12.7 → 11.5–15.1 | 225–228 → 225–230 | 464–467 → 461–465 |
| 8 poor archive readers, 400 ms | 240/240 → 240/240 | 88.0 → 95.0–95.3 | 4.9–5.9 → 5.1–6.0 | 166 → 167 | 524 → 524 |

**Budget about 1 MiB per reader for separate control in this build.** Each adds two socket endpoints, TLS state and a worker on each side. No dependable throughput improvement emerged. On the fast poor link workload four out of five publications were superseded. Use this for current state. Use a reliable stream or operations for alarms, logs that must be preserved and edits.

The [first comparison](watch-pair.jsonl) and [reverse](watch-reverse.jsonl) overlapped other work including compilation. CPU varied substantially. [Before](watch-baseline.jsonl) and [after](watch-generic.jsonl) moving the codec, the initial single sweeps showed higher CPU after the change. Those observations overlap the variation seen in later single-lane runs. The payload envelope added about 7 bytes per replacement. A dedicated in-process codec benchmark is needed to attribute CPU cost. Results do not establish lower CPU, WAN performance, or frame time.

The simulator models complete application frames. Every connection has an independent budget and deterministic jitter sequence. Poor means 100 ± 35 ms each way at 256 kbps. Handshake and TLS overhead are outside that simulation. The trials do not model congestion across a shared uplink, packet loss or internet trust.

## How to reproduce

Use the research branch for the full comparison. Python only stages apps and instruments the experiments. The native runner owns all live connections.

```sh
cargo build --release --locked -p kui-cli --features watch-preview --target-dir target
cargo test --locked -p kui-cli --features watch-preview --bin kui
cargo test --locked -p kui-cli --features watch-preview --test document
python3 -B experiments/pulse/pulse_test.py
cd experiments/gui-pipes
lua watch_test.lua
python3 -B network_ui.py
python3 -B network_test.py
python3 -B control_test.py
python3 -B watch_cost.py
python3 -B watch_cost.py --reverse
```

For interactive use, run `python3 -B network.py --readers 2 --revoke-after 20` in this directory. Add `--single-lane` for comparison. [The earlier measurements](NETWORK.md) include the original shared versus separate transformation comparison.

## Release decision

Keep the capability behind the feature flag. The useful common boundary so far is an approved, replaceable byte value with a lifetime and one bounded credit. Both apps can discard intermediate state. Their projections are ordinary installed code. The local file monitor by itself would be simpler with a direct metadata read. Its purpose here is to test the same connection and failure semantics with a very different payload.

Before promoting the API, test a shared constrained link with unrelated clients, long idle and reconnect churn, bounded admission under pressure, real suspend and accessibility output, and a second supported OS. Try multiplexing withdrawals from one publisher before committing to a dedicated connection for every view. Moving beyond one machine also requires replacing shared-clock assumptions, defining identity and enrollment, and testing independent versions. The marker and the loopback certificate do not establish an application sandbox.
