# Can a client catch a restore that the server missed?

**Yes, if it observed evidence that the restore erased.** The previous
[bounded receipt prototype](remote-receipts.md) detects a database restored
without its witness. This experiment restores a consistent pair. The two
server files agree. A returning viewer can still know that the service
once got further, or that it is now on a different branch.

See the [shared observation follow-up](remote-shared-witness.md) for offline Alice,
Bob’s reconnect checks and the SQLite versus weekend-db storage comparison.

## Try the three release apps

Run from the repository root in separate terminals with Python 3 and Rust.
Folio also needs OpenSSL and the `wasm32-unknown-unknown` Rust target.
The simulators use disposable
backup copies and preserve the original databases.

```sh
python3 scripts/compare-remote.py --chat --pair --restore-pair --stats
python3 scripts/compare-remote.py --shop --basic --restore-pair --stats
python3 scripts/folio.py --fault restore-pair
```

* Chat — Send a post and wait for both windows to see it. Press Ctrl+7.
  Both should report a history mismatch and keep their cached view. Queue a
  second message while disconnected. Press Ctrl+7 again to restore the current
  host. Only the current history should receive the new message.
* Shop — Place a demo order and wait until the receipt is visible. Press
  Ctrl+7. The cached receipt remains visible with writes paused. Press Ctrl+7
  again to reconnect to the current ledger. The socket probe also tries the
  narrower case of a backup taken immediately before confirmation.
* Folio — Allow sync in both editors. Edit **online** and wait until both see
  the new revision. Cut both links, type different drafts and reconnect.
  The first reconnect proposal switches the service to the launch-time pair.
  Look for “Client saw newer or different history”. Relaunch without the
  fault flag to use the preserved current database and drafts.

The link starts at 350 ± 35 ms each way and 256 kbps. Chat and shop use
Ctrl+3 for profiles, Ctrl+4 for cuts and Ctrl+6 to lose a receipt. Use
`--ledger PATH` to retain the server and per-client files across launcher
runs. Folio uses `${CARGO_TARGET_DIR:-target}/folio-witness` by default.

## Evidence and decisions

Each durable transition advances a position and generates a random 128-bit
stamp. The [transaction](../crates/kui-cli/src/modules/receipt_window.sql)
keeps the last 64 points independently of the receipt count. A quote can
change before there is any order. Rejections and retention changes can
also advance this history without changing visible text.

The client saves its last observed point. On reconnect, the service compares
that point with its own history **before** processing any queued intent.

| Evidence | Action |
| --- | --- |
| No prior observation | First contact. No rollback claim is possible. |
| Client position greater than current tip | Pause this connection for rollback. |
| Position present with another stamp | Pause this connection for divergent history. |
| Position present with matching stamp | Resume. This includes a legitimate newer server. |
| Position too old to compare | Hold local work. The history is unverified. |

The [document viewer](../crates/kui-cli/src/remote/document/witness.rs)
saves a point per outbox and client. It sends a Witness record immediately
before Join, Follow or Resume without waiting for a reply. The host stops
that peer before dispatch and sends a small error document. The viewer keeps
its original point and cached view. It can retry against a repaired service.
A new authority needs separate local storage. In this demo the launcher
chooses that storage, with no authenticated service identity.

FOLIO/06 puts a 24-byte binary point in the reconnect request and replies
that carry state. Both Lua and Wasm persist it with the editor checkpoint.
The generic viewer still forwards opaque worker traffic. A mismatch or gap
holds the draft without issuing another write. The 64-point bound deliberately
favors caution. A long-offline client needs a trusted re-enrollment or history
proof beyond this prototype.

## What the probes demonstrated

In [chat](../crates/kui-cli/tests/document/operations.rs), Alice observed a
post. After the paired restore her next append was blocked with zero writes
on the old database. Bob had only seen the common ancestor. His append
succeeded. Alice detected a fork both at the same position and after Bob
advanced past her position. Returning to the original service let Alice's
queued append commit. The older Bob could not protect Alice or detect the
lost post on his own.

| Paired restore scenario | Observed time |
| --- | ---: |
| Folio, both native editor drafts held | 689 ms |
| Chat, pending append blocked | 726 ms |
| Chat, equal position or longer divergent branch | 730 / 727 ms |
| Checkout, restored unconfirmed quote blocked | 714 ms |

These are single local runs. Folio times the slower of two release headless
editors. Document tests time connected sockets to the first response from
debug hosts, excluding restart and display time. The 59,000-byte Folio
disjoint edit case still took two requests and three downstream records,
754 ms and 599 application bytes. The checkpoint costs 24 bytes per
participating record. One ordinary edit with peer push went from 235 to
283 bytes. See [faults](remote-client-witness-faults.jsonl) and
[baseline runs](remote-client-witness-timing.jsonl).

## weekend-db as client storage

The separate [storage probe](../scripts/probe-weekend-witness.py) uses the
local weekend-db checkout at `0153bbe8` as a temporary Rust path dependency.
It takes 100 real Folio checkpoints per size and stores the latest point
and a draft with operation bytes in one [transaction](../scripts/weekend-witness.rs).
It closes and reopens the database, checks both values and uses the recovered
point to distinguish the live service from a jointly restored pair. The
original point also falls outside the 64-point window and yields unknown.

| Draft | Commit p50 / p95 | Reopen and read | File after 100 commits | After offline compaction |
| --- | ---: | ---: | ---: | ---: |
| 2,048 B | 8.96 / 11.49 ms | 1.76 ms | 1,675,264 B | 36,864 B |
| 59,000 B | 9.19 / 15.71 ms | 4.88 ms | 7,409,664 B | 94,208 B |

[Measurements](remote-client-witness-weekend.jsonl) are for full replacements
on this Mac. No SQLite comparison was run. Offline compaction took 34–43 ms.
The live apps retain the existing SQLite service and client files. A useful
next experiment is a background weekend-db client store for checkpoint,
outbox and cached rows with coalesced draft writes. Keep the durable barrier
before sending an operation. Rewriting full drafts on the UI thread would
consume much of a frame.

The project's `docs/replica-progress.md` has a closely related observation
model. Its revision and digest checks motivate retaining evidence for recent
ancestors too. The replication tooling could provide a separately operated
observer. Running another file inside the restored backup set does not create
an independent witness.

## Boundaries

These are trusted loopback clients talking to an honest service with stale
storage. The stamps are unsigned observations. A client is allowed
to stop its own session only. A client with no relevant observation can still
write on the stale branch. If the only acknowledgement was lost before any
client observed the change, the restore may be indistinguishable from a
request that never committed. Detecting a divergence cannot recover lost
bytes. For checkout, use an independent order or payment record before any
uncertain retry.

```sh
cargo test --locked -p kui-cli --features surface-wasm --test document client_witness -- --nocapture
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
uv run scripts/bench-folio-sync.py --resume --window-faults
uv run scripts/bench-folio-sync.py --resume --drop-ack
python3 scripts/probe-weekend-witness.py ~/projects/weekend-db
```
