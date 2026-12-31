# Can we save the witness round trip?

**Yes for a warm, cooperative reconnect.** The viewer can check an observation
already delivered to it. It can't tell whether a newer publication is still
in flight. For checkout the shop waits for a separate durable acknowledgement
before exposing the receipt. That decision has a measurable latency cost.

These are opt-in, trusted loopback prototypes extending the
[shared witness experiment](remote-shared-witness.md). Use a separate mailbox
and fresh paths per service. The same Kui Lane simulator runs at 350 ± 35 ms
per direction and 256 kbps. Profile changes in the UI affect the app link.
The independent mailbox keeps the fixed profile.

## Try the release apps

```sh
python3 -B scripts/compare-remote.py --chat --pair --shared weekend --prefetch --restore-pair --offline 30000 --stats
python3 -B scripts/folio.py --shared weekend --prefetch --incremental-store --fault restore-pair
python3 -B scripts/compare-remote.py --shop --basic --shared wal --confirm-publication --restore-pair --handoff
```

* Cut Bob's chat link with Ctrl+4. Queue a post, send from Alice and wait
  for Bob's new `prefetched position` in the launcher. Close Alice. Press
  Ctrl+7 on Bob before his link returns. The stale host pauses his post.
  Press Ctrl+7 again to release it on the original service.
* Grant both editors sync. Cut Bob's app connection, edit online as Alice
  and wait for publication and delivery. Close Alice, type on Bob and
  reconnect. The paired restore happens just before processing his proposal.
  Restart without the fault flag to return to the original service. The
  incremental store uses separate files with a `-delta` suffix. Changing
  modes does not migrate earlier drafts.
* Place an order, then close the first viewer. Bob opens against the
  startup snapshot. Ctrl+7 restores the current host. Add
  `--drop-publication-ack` to see a saved order held for confirmation.
  Use **Check status** to republish. The existing **After commit, before
  receipt** fault kills the host before publication starts.

The shop and chat default to scratch data. Use `--ledger PATH` for stable
files. Folio uses `--state DIR` or `${CARGO_TARGET_DIR:-target}/folio-shared-ENGINE`. Use
`--shared wal` for SQLite WAL. The weekend-db adapter uses the checkout at
`$WEEKEND_DB` or `~/projects/weekend-db` and the local Cargo cache.

## What changed

**Chat and Folio.** A [background subscription](../crates/kui-cli/src/remote/document/shared.rs)
asks for updates with a reserved 24-byte watch request. Pushes contain only
the position and stamp. A heartbeat repeats the point every 650 ms while
idle, about 37 payload bytes/s per viewer. The relay schedules propagation
of new records concurrently with any in-flight heartbeat. An earlier
implementation serialized those waits and reproduced a stale read even
on the normal link. A separate app cut leaves the watch alive. Folio
creates it only after sync is granted and releases the subscription on
revocation. The viewer keeps its own pin and sends both checks ahead of
the pending intent.

On a cache miss, stream error or sample age of 1.1 s, reconnect uses
the original synchronous read. A failed read holds the connection. A
regression or equal-height conflict with an observation in memory also
holds it. On cold start the read and stream setup can overlap. The watch
is volatile. The freshness limit is measured from receipt, so it cannot
bound the age of delayed packets at their source.

**Checkout.** The [shop](../addons/kit/samples/shop/main.lua) commits
the order and operation receipt together. A host thread reads the
committed point and asks the independent service to persist it. The
coroutine waits for the exact point to come back. Startup, status checks
and duplicates take the same path. Viewer publication is disabled in this
mode and the viewer retains its synchronous check on reconnect. This
keeps a cold second shopper independent of Alice's viewer. The mailbox
records a history point, never order contents. The demo serializes one
outstanding checkout and assumes honest peers. A local commit and an
external publication are separate transactions. If the host disappears
before publishing and only a stale backup survives, an unconfirmed
order may be lost. The witness can't recover it.

## Reproduce

```sh
python3 -B scripts/probe-shared-witness.py --engine weekend shop chat folio
python3 -B scripts/probe-shared-witness.py --engine weekend --fast --incremental-store relay chat folio shop
python3 -B scripts/bench-shared-store.py --incremental
```

The [socket probes](../crates/kui-cli/tests/document/sharing.rs) use
real release hosts. [Folio](../scripts/probe-shared-witness.py) runs
headless native controls with the Lua and Rust WASM workers over TLS.
Both storage modes use weekend-db in these network runs. The second run
also enables incremental storage in Folio. Timings are representative
single runs. The checkout probe schedules the intermediate busy frame and
receipt by their arrival times to allow normal overlap.

| Release action | Previous policy | New policy |
| --- | ---: | ---: |
| Chat, detect paired rollback | 1,385 ms | 718 ms |
| Folio, detect paired rollback | 1,362 ms | 705 ms |
| Folio, normal reconnect | 1,407 ms | 743 ms |
| Folio, cold connection | 1,409 ms | 1,408 ms |
| Shop, confirmation click to receipt | 809 ms | 1,457 ms |

[Raw network measurements](remote-prefetch.jsonl). In both warm handoffs
Alice exited before Bob resumed. Chat's test observer checked how long
Bob still had to wait for the expected position before timing a warm hit
(0 ms in this run). The viewer never knows the expected stamp ahead of
time. Folio used the native viewer without a stamp gate. Both rejected
the stale host with zero receipts. The editor recovered Bob's unsent text
after process restart. The negative controls with only the previous point
accepted both stale writes. In the shop, a normal order, a dropped relay
acknowledgement and a host kill after local commit produced three orders
and three receipts. The stale quote produced zero.

**A cache hit is weak evidence.** The gap probe paused push delivery while
allowing the relay to durably acknowledge a newer point. At 676 ms from
the start of publication Bob still returned the earlier value. After the
sample expired, cutting the query path held reconnect. Restoring just
queries cost 661 ms. A cooperative service and trusted mailbox can still
miss rollback during the gap. Use this mode for recoverable operations
only when that risk is acceptable. Otherwise keep the synchronous read
and require confirmation before reporting success. In a deployment, the
service-to-witness path could be much shorter than the last mile simulated
here. Its independent failure domain matters more than proximity.

## Incremental weekend-db checkpoints

Folio reuses its [revisioned MessagePack journal](../crates/kui-cli/src/remote/document/checkpoint.rs).
A writer computes differences against the last acknowledged state and
advances its base only on commit. Each [adapter](../scripts/shared-store.rs)
checks the next index. weekend-db stores an immutable segment plus a head
in one transaction. SQLite WAL stores ordered rows. A new seed replaces
the prior generation atomically at 128 segments or 1 MiB. The key count
is bounded. Physical file growth can continue until compaction.

[Raw storage measurements](remote-incremental-storage.jsonl). Synthetic
offline editing with the real encoder and local adapter on arm64 macOS,
weekend-db 0153bbe8, SQLite WAL with FULL synchronization and fullfsync.
Each trial inserts one byte 160 times into an overlay with a stable
same-size reducer checkpoint. The table reports medians of three runs per
configuration. Payload counts bytes sent to the adapter excluding common
framing. File sizes include sidecars at the last process kill. The save
timer includes encoding, IPC and commit. Machine load varied in the
initial run, so this table uses the separate rerun without concurrent builds.

| Initial text | Engine | Mode | Payload over 160 saves | File at kill | Save p50 / p95 |
| --- | --- | --- | ---: | ---: | ---: |
| 2,048 B | weekend-db | Full | 670,320 B | 2,658,304 B | 8.85 / 10.95 ms |
| 2,048 B | weekend-db | Incremental | 18,438 B | 2,666,496 B | 8.91 / 10.95 ms |
| 2,048 B | SQLite WAL | Full | 670,320 B | 2,677,816 B | 3.02 / 4.03 ms |
| 2,048 B | SQLite WAL | Incremental | 18,438 B | 745,536 B | 3.01 / 4.05 ms |
| 59,000 B | weekend-db | Full | 18,894,960 B | 20,353,024 B | 8.88 / 11.05 ms |
| 59,000 B | weekend-db | Incremental | 246,246 B | 2,887,680 B | 8.92 / 10.99 ms |
| 59,000 B | SQLite WAL | Full | 18,894,960 B | 4,489,248 B | 3.03 / 5.03 ms |
| 59,000 B | SQLite WAL | Incremental | 246,246 B | 984,496 B | 3.01 / 4.03 ms |

All 72 process kills immediately after acknowledged saves 128, 129 and
160 recovered byte-for-byte. All 24 post-compaction reads matched. No
power failure was simulated. For the large case weekend-db dropped from
20.35 MB to 2.89 MB during editing. After compaction the incremental file
was larger (278,528 versus 147,456 bytes) because it still retained
segments. Tiny edits also carry per-key overhead. The experiment supports
incremental storage for large drafts and SQLite WAL for latency-sensitive
local saves. Keep draft writes coalesced on the background thread.
