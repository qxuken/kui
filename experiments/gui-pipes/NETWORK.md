# A live selection over a network watch

This macOS experiment moves the last edge of a [trusted transform chain](SHARED.md) to a loopback TCP socket. The source and its synchronous mappers share Lua tables. Only values cross the socket. The reader runs the existing sample planner or time context panel and the inspector locally. Changing an allowance has no network dependency. The planner's output is a validated subset over the same immutable window.

**Latest experiment.** [Pulse and the watch preview](WATCH-PREVIEW.md) test a second payload and an independent connection for withdrawal. The measurements below describe the earlier single-connection implementation.

## Try it

From the repo root on a trusted Mac, run

```sh
cargo build --release --locked -p kui-cli --features watch-preview --target-dir target
python3 -B experiments/gui-pipes/network.py --readers 2
```

Click Allow live view in each reader or focus it with Tab and activate it. Change the allowance, cycle links with L, cut one for three seconds with D or stop it with S. A stopped reader needs a new Allow. A link change or a cut resets the selection. Close both to remove the temporary workspace. One failed reader leaves the others running. To withdraw access from the first reader only, add `--revoke-after 20`. Use `--mismatch --allow` to refuse an incompatible profile at open. Use `--panel context --recipe captures` for an alternative view. Add `--interval 50` for rapid replacement. `--allow` approves all requested readers on launch. The optional `--shot PATH` saves one window capture, disclosed at launch and in preview. No data-bearing screenshots are enabled by default.

## Trial contract

The launcher installs a recipe, endpoint, ephemeral certificate and individual random credentials in a private temporary directory. Programs run with ordinary local account privileges. Trust them all. A missing or revoked grant stops delivery. Revoking the last grant stops sampling and keeps the denial endpoint alive until expiry. The launcher admits eight readers, with room for up to 32 simultaneous socket handlers during turnover. The preview is a cooperative permission decision. Possession of a reader credential is sufficient to impersonate it. This trial cannot enforce isolation, recognize a person, verify honest labels, prevent recording, or erase rendered pixels, accessibility history or copies retained by native code. Only use synthetic data.

* One binding uses a data connection and, by default, a separate connection for withdrawal. Use `--single-lane` for the earlier scheduling policy. Pin the ephemeral localhost trust root. The first request carries a secret, launcher-assigned recipient, exact meaning, issuer, dataset, epoch and absolute grant expiry on this same Mac. All fields must match the server entry. Every request rechecks permission. No cached authorization across launches. No dynamic schema or code distribution.
* Fixed [occurrence contract](CONTRACT.md), partial tail of 32, read-only, no export. Profiles are local agreements for this experiment. Capture bytes are per capture. Specimen bytes sum visible captures by accession only when all visible sizes are known. Archive bytes round that sum up once to 4096. Unknown or overflowing sizes remain absent. A known zero costs zero. The unrelated samples recipe uses synthetic sizes. Rows disappearing convey no deletion.
* The magic `KW02` identifies this version. A four-byte big-endian length bounds a MessagePack record to 2 KiB upstream or 128 KiB downstream. This is a same-build positional format with no version negotiation. Malformed or unknown complete replies are terminal. A truncated connection counts as transport loss. See [wire types](../../crates/kui-cli/src/modules/watch.rs). Open and first credit are fused. One sequential ticket may return a complete replacement with increasing ordinal or a confirmation of an unchanged ordinal. Both require a fresh permission and source freshness check. A confirmation explicitly spends the ticket. It differs from generic transport progress. Terminals include denied, incompatible and withdrawn.
* No read-ahead. The server holds a shared latest cut and waits at most 900 ms for changes. Only the next request can obtain a new one. A second connection watches for withdrawal while no data credit is available. A local Stop retires the generation and closes the socket immediately. In single-lane mode a remote withdrawal can wait for another credit. A message already released can still arrive. Lua rejects stale wakes and actions, clears both managed panels on observed loss and checks expiry on update and view. Authority lasts at most five seconds from requesting credit, capped by a 15 minute grant. Actual redraw depends on scheduling. A suspended UI can still display a stale screenshot.
* After a transient loss, backoff starts at 750 ms, doubles to 12 seconds and adds 0–250 ms jitter. Three accepted responses reset it. Then the reader continues with the same approved scope. No automatic approval of a changed grant, endpoint or publisher incarnation. Every reopen starts with a full cut and fresh panel state. Source revision strings are scoped to that binding. Only the transport ordinal measures skipping. No event replay or reliable notification. No drafts, offline cache, uploads or persistent recipes.

## Adding a source or panel

Add a trusted recipe to [the staging table](network.py) using the frozen [provider and mapper contracts](TRANSFORMS.md) and an explicit meaning. The final issuer and dataset must match. To switch the subset panel, install a [selector](PORTS.md) and name it in PANELS. The terminal inspector is fixed for this trial. Each stage gets a validated window. A source must keep its issuer and dataset even when a mapper would hide the change. The example timestamps are simulated. A group uses the latest visible capture of that specimen. The time context panel can therefore move a rescan to a new moment. Do not retain or mutate borrowed tables. Authority covers both panels together. Separate recipients require separate watches.

See [the networking guide](../../docs/kui-networking.md) for the larger design. The experiment tests the read path only. The [tuple codec](occurrence_wire.lua) owns the occurrence schema. [Pulse](../pulse/README.md) uses the same session with one integer.

## Cost and scope

[The benchmark](network_cost.py) runs release headless native processes including real Lua callbacks and the two-stage pipeline. It uses the existing simulator on framed application bytes, excluding TLS and handshake overhead from simulated bandwidth. Every connection has its own up and down lanes and the same deterministic jitter sequence. Poor means 100 ± 35 ms each way and 256 kbps per direction **per reader**. Eight readers can use 2.048 Mbps each way in aggregate. This does not model a shared bottleneck, independent jitter, real packet loss or a WAN.

The first implementation used one TLS connection per reader. A source and one or eight readers are sampled after warm-up. The driver sums Mach CPU counters, RSS and physical footprints of those processes only. CPU percent uses one logical core as 100%. Memory is an end snapshot. Time is from before source sampling through projection, before painting. Logs include local file writes. Latency covers delivered updates only. Age samples the latest delivered source timestamp at each millisecond through the end of the observation window, including silent intervals. The worst figure is the highest individual reader p95 age. A low delivery latency does not imply fresh data.

```sh
cd experiments/gui-pipes
lua watch_test.lua
python3 -B network_test.py
python3 -B network_ui.py
python3 -B network_cost.py
python3 -B network_cost.py --reverse
```

These commands now exercise the current two-connection implementation. See [the comparison](WATCH-PREVIEW.md) for how to run both modes. The [initial run](network-first.jsonl) ticked every 250 ms and the [second run](network-adaptive.jsonl) replaced a timer per delivery. Both are historical measurements. The final implementation retains the earlier pending wakeup when possible and recomputes its deadline when it fires. The first two logs lack time-weighted age and timer counts. Run order, host load and changes to validation make this an exploratory comparison.

## Results on the release runner

Apple M3 Pro, macOS, one machine. The two [complete](network-results.jsonl) [sweeps](network-repeat.jsonl) reversed case order. Tests and other work ran concurrently on the same desktop. Values are ranges across two observations. Counts sum both sweeps. A requested 50 ms interval produced 87–90 publications per five seconds. The 400 ms runs produced 20 publications in eight seconds.

| Profile | Requested ms | Readers | Link | Delivered / possible | p95 delivery ms | Worst p95 age ms | CPU % | Footprint MiB |
|---|---:|---:|---|---:|---:|---:|---:|---:|
| Archive | 400 | 1 | Local | 40 / 40 | 1.6–2.4 | 387–388 | 0.5–0.9 | 16.8–17.0 |
| Archive | 400 | 8 | Local | 320 / 320 | 2.0–3.5 | 387–390 | 3.5–5.6 | 86–87 |
| Archive | 400 | 1 | Poor | 40 / 40 | 168–170 | 530–533 | 0.7–0.9 | 17.0–17.1 |
| Archive | 400 | 8 | Poor | 320 / 320 | 171 | 534–535 | 5.8–6.9 | 87–88 |
| Archive | 50 | 1 | Local | 179 / 179 | 2.3–2.7 | 55–56 | 5.1–7.1 | 17.4–17.7 |
| Archive | 50 | 8 | Local | 1,400 / 1,400 | 3.0–3.5 | 56–57 | 23–30 | 90.5–90.7 |
| Archive | 50 | 1 | Poor | 40 / 177 | 199–206 | 430–439 | 2.6–3.2 | 17.4 |
| Archive | 50 | 8 | Poor | 320 / 1,408 | 202–211 | 442–450 | 8–10 | 91 |
| Captures | 50 | 8 | Local | 1,416 / 1,416 | 4.2–4.4 | 56–57 | 30–33 | 109 |
| Captures | 50 | 8 | Poor | 290 / 1,416 | 226–227 | 475–479 | 7.5–9.5 | 92–93 |

**Keep the one-credit watch for replaceable state.** On a poor link the eight archive readers consumed only 23% of the fast publications, yet the worst p95 age improved by roughly 85 ms over the slower publisher. Credit limits backlog and makes loss visible. Keep reliable events, alarms and edits on a different path. The smaller archive representation averaged about 1.1 KB against 1.7 KB for 32 captures. These are different views of the data. Neither this comparison nor the headless timing establishes user input latency.

**Avoid a periodic refresh just for status.** In a five-second local capture run each reader scheduled five timers while accepting 89 deliveries. CPU moved both ways across workload variants. The timer counts justify the simpler scheduling rule. This experiment cannot isolate a CPU speedup from it.

### Rechecking the original placement decision

The [local process versus shared comparison](network-placement.jsonl) is separate. It uses the existing native spool workload and the same rebuilt release executable. Each cell gives process → shared for the first and reversed pairs, each with 64/64 deliveries to one reader.

| Pipeline | MiB A | MiB B | CPU ms per publication A | CPU B | p95 ms A | p95 ms B |
|---|---:|---:|---:|---:|---:|---:|
| Eight increments | 72.5 → 25.1 | 72.4 → 24.9 | 12.96 → 6.64 | 13.50 → 5.94 | 17.77 → 8.49 | 18.21 → 8.28 |
| Group and allocate | 30.4 → 23.5 | 30.2 → 23.7 | 5.88 → 3.08 | 6.56 → 5.43 | 7.66 → 5.41 | 7.41 → 5.79 |

Both new pairs favored sharing. [Earlier pairs](SHARED.md) found mixed latency for two stages and no consistent benefit from removing the codec alone. Process boundaries also cost scheduling, fan-out and file replacement. Keep the choice explicit. In the local placement tests the shared map host is separate from publisher and reader. Here the network prototype instead runs trusted maps inside the publisher. These workloads cannot be subtracted to estimate the cost of TLS.

To repeat the placement check from this directory, use

```sh
python3 -B - <<'PY'
from shared_cost import run,complete,exit_on_signal
exit_on_signal()
for case, depth in [("increment",8),("specimens",2)]:
    for modes in [("process","shared"),("shared","process")]:
        assert complete([run(r,case,depth,1,64,100,2) for r in modes])
PY
```

[Twenty reviewer roles, fixes, rechecks and remaining questions](NETWORK-REVIEW.md)
