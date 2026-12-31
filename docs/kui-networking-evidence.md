# Kui networking · Evidence behind the proposal

[Read the design](kui-networking.md) · [Peer review](kui-networking-review.md) · [Earlier retrospective](kui-retrospective.md)

The first retrospective stops at `ce829221`. This note connects it to the later composition work through `c2d54557` and adds one new example about meaning across reconnects. Three kinds of evidence matter here. Historical results come from the named experiment, reruns exercise this tree, and the proposed watch is a local model. No run joined the document server, a permission broker and remote GUI pipes end to end.

## What changed our minds

| Question | Evidence from the original experiments | Consequence |
|---|---|---|
| Can the server just paint? | [Preferences](remote-node-experiment.md) opened with 32,392 B of drawing data and resources or 2,307 B of document data with Kit installed. Disconnection froze the drawing stream. | Keep typing and layout close to the user. The measurement excludes installation and connection setup. |
| Does local interaction require a second app? | [Preferences](remote-unified.md) kept one Lua view across server, worker and embedded placements. The [native document state](../crates/kui-document/src/lib.rs) tracks pending field edits separately. | The owner computes results. The viewer can handle native gestures and selected value bindings. A field removed on reconnect can still lose its target. |
| Can a viewer interpret an optimistic card? | [Chat and checklist](remote-collections.md) shared keyed collections. The million-message scenario used generated IDs and paged geometry. [Collection probe](../examples/lua/tools/collection-probe.lua) exercised the fallback from a bounded change history. | Preserve draft, focus and targets by key. Do not infer million-row database performance or lossless delivery. |
| Must the page run every interaction? | The [shop](remote-priorities.md) switched local presentations. The [game](remote-surface.md) could survive page loss. [Folio](remote-folio-document.md) ran Lua and Rust Wasm owners behind native controls. | Separate installation, display and grants. [Signed resource experiments](remote-assets.md) give no general executable download policy. |
| What pays for itself on a poor link? | A one-byte edit to a 59,000 B [Folio note](remote-folio-sync.jsonl) took 177,054 B across three records in full sync and 143 B incrementally. [Median FOLIO/03 reconnect over three runs](remote-folio-resume.md) fell from 2,211 to 745 ms with separated edits and a retained base. A lost reply took 2,044 ms. | Send eligible pending edits with the cursor. Preserve a path for review when changes overlap. Later receipt protocols add different costs. |
| Does one transport solve contention? | In the [shop path trial](remote-design.md), median basket latency after a single dropped packet fell from 71.32 to 45.81 ms with separate QUIC streams and from 70.34 to 45.17 ms with separate TLS/TCP connections. The middle hop had 20 ms delay each way and 12 trials per cell. | Separate bulk and interaction. Neither result predicts the winner on the internet. The actual page legs still used plain loopback TCP. |
| Can an old view prove a write succeeded? | [Chat](remote-operations.md) recovered Alice's earlier decision while Bob's newer row was visible. [Pruning](remote-receipts.md) made an absent decision ambiguous. [Client observations](remote-client-witness.md) exposed some joint restores of the ledger and its witness. | Use receipts and independent continuity evidence when needed. A new client with no evidence cannot establish freshness. |
| Can a second client help? | [Prefetch](remote-prefetch.md) brought warm chat rollback detection from 1,385 to 718 ms. A delayed publication still returned an old point after 676 ms. A separately acknowledged shop publication raised confirmation time from 809 to 1,457 ms. | Choose success conditions by risk. A mailbox does not reconstruct an order. [Incremental local storage](remote-incremental-storage.jsonl) reduced write volume without removing the durability barrier. |

The Folio reconnect and prefetch runs simulated 350 ± 35 ms per direction at 256 kbps. Prefetch timings are individual observations. Folio simulated service records after the loopback TLS handshake and excluded the outer page and GPU.

The [older transport diagnosis](remote-protocols.md) describes an earlier runner. The retained [viewer](../crates/kui-cli/src/remote/document/viewer.rs) has pulse and credit handling. Folio's [independent transport](../crates/kui-cli/src/remote/document/service.rs) has a 64 KiB limit, two 16-entry channels and a bounded delayed receive queue. It also recognizes witness records. Treating it as an entirely opaque, independently scheduled production channel would overstate what works. Congestion and closure can both look like a failed send.

## Did anything unexpected compose?

1. [First freeze](../experiments/gui-pipes/README.md). A planner could make useful choices from a selection without changes to the original producer. The first trial used trusted modules and ordinary local data.
2. [Derived selection](../experiments/gui-pipes/DERIVED.md). Compare `git diff --name-only f51c3331 8ca0c70b`. The independent provider and consumer introduced their own directories. The same panel could consume a subset and publish another. The reverse-order result below demonstrates that a graph must preserve order.
3. [New rows](../experiments/gui-pipes/TRANSFORMS.md). Grouping 32 captures yielded seven visible specimens. Five lacked complete sizes. Two equally labeled trees needed different accession IDs. Identity came from the adapter's knowledge. A common label was insufficient.
4. [Native fan-out](../experiments/gui-pipes/NATIVE.md). Eight stages and eight readers measured 207.70 ms p95 with polling, 22.69 ms with Python watchers and 23.26 ms with native wakeups. One suspended reader skipped 99 revisions. The OS shares a wakeup. Each process still reads and decodes.
5. [Shared placement](../experiments/gui-pipes/SHARED.md). Eight synthetic maps and one reader used 25–26 MiB of summed physical footprint in a shared host versus about 73 MiB in separate processes. One-stage controls were noisy. Adding JSON back inside one host failed to establish a consistent latency penalty. Deeper results apply to short synthetic identifiers. The UI launcher accepts up to four maps and a 384-byte ancestry limit.

The last two measurements used headless receipt times. They cannot establish pointer-to-paint latency. Local files carry copies and the modules run with the user's privileges. They have no networked access control. The challenge exercised part of [trial B](kui-composition-trials.md). The frozen multi-host trial, approved saved recipes, protected nonvisual paths, comparative dashboard study and general source substitution remain open.

## Rerun on this tree

Commands below ran on an Apple M3 Pro, macOS 27.3.1, using the local Cargo and uv caches and Lua 5.5.1. Run from the repository root. Remove offline flags if preparing a new development environment.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo test --offline --locked -p kui-document
cargo test --offline --locked -p kui-cli --features surface-wasm --test document durable_
CARGO_NET_OFFLINE=true uv run --offline scripts/probe-preferences.py
cd experiments/gui-pipes
lua subset_test.lua
lua allocation_test.lua
lua watch_model_test.lua
python3 -B trial.py
python3 -B shared_test.py
python3 -B shared_route.py
```

- Five [document tests](../crates/kui-document/src/lib.rs) passed, including a field hidden by an earlier replayed edit, sequence ordering and reconnect. Four [durable chat and checkout tests](../crates/kui-cli/tests/document/operations.rs) passed for restart, pruning, expiry and rollback. This command doesn't cover Folio or external payment effects.
- [The Preferences probe](../scripts/probe-preferences.py) launched a release loopback server and a separate child worker, checked action sequences, equal saved settings and worker reopen. Framed server MessagePack bytes for open / first edit / next edit / toggle / save were **2,117 / 2,020 / 1,842 / 1,863 / 2,211** with original patches and **2,115 / 660 / 141 / 360 / 2,209** with named slots. Saves still reshape the tree. One run, server-to-viewer bytes only. Compression and IDs can move the exact counts. The child transfer was uncompressed.
- A release server and viewer connected on an ephemeral loopback port with the guide's binary document settings, 350 ± 35 ms each way and 256 kbps. With `--stats --disconnect-after 2400 --offline 12000`, the first stream and the stream after the automatic 12-second outage both opened at document 1 with 14 actions and a 2,116 B frame. This checks reconnection and a fresh root. It does not measure user input latency.
- [The matrix](../experiments/gui-pipes/trial.py) ran the Harbor, neutral and museum fixtures. Planner then scrubber returned `D-11` and reversing them produced an empty result. The local demo command also produced four native screenshots with `--shot-dir`.
- [The shared-host test](../experiments/gui-pipes/shared_test.py) counted one decode, two encodes and one write across four grouped transforms, versus four, eight and four when separated. It checked invalid rows, repeated renewals, a throwing mapper, reused buffers, stop and expiry. [The live route test](../experiments/gui-pipes/shared_route.py) passed both placements. Twice a suspended segment expired downstream. After external resume it observed the upstream pause and only restored rows on fresh output.

## The new counterexample

[The Lua fixture](../experiments/gui-pipes/watch_model_test.lua) gives the actual [grouper](../experiments/gui-pipes/by_specimen.lua) two one-byte captures for one specimen. It applies the [allocation rule](../experiments/gui-pipes/allocation.lua) in both orders. For the reverse order it explicitly restores the camera kind needed by the grouping adapter. It constructs two valid values with the same key and shape. They differ by 4,096 B.

The [reader model](../experiments/gui-pipes/watch_model.lua) refused a different profile at open and during delivery. It rejected an old binding, an old ticket under the new binding, changed epoch and expired attempt. A new binding could reuse the same ordinal with different content. A missing size produced an available empty partial selection, while a known zero remained visible. A deliberately false declaration let the 8,192 B value through. That last result is a limit on the design.

The model has a trusted caller, no socket, no wire decoder, no timer-driven paint withdrawal and no durable state. The next useful evidence is a different implementation passing the same cases through a real transport. Until then the proposal remains a design for a trial.
