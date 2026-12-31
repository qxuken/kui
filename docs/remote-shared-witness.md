# Can an offline Alice protect Bob?

Yes, once another copy of her observation has reached a place Bob can read.
This throwaway prototype uses an independent mailbox for one trusted group
and one service. Alice can quit, Bob can miss the entire update, and the
service can restore both its database and its matching witness. Bob can
still detect the restore before submitting work to the app.

**Counterexample.** With only the previous observation in the mailbox, the
same rollback passed every check on a disposable copy. Chat accepted a post,
Folio accepted the offline edit, and the shop let a second client confirm the
old quote. A receipt on Alice's screen and a confirmed publication to the
mailbox are separate events. The demo logs `witness shared, mailbox position N`
after the second event.

See the [prefetch and confirmed checkout experiment](remote-prefetch.md)
for the next round of measurements and incremental checkpoint storage.

## Try it

From the Kui checkout, use one of these release launchers. Each starts its
own loopback mailbox. Choose `wal`, `sqlite` (DELETE journal), or `weekend`.
The last option builds against the local weekend-db checkout at
`$WEEKEND_DB` or `~/projects/weekend-db`. The adapter builds offline using
the Cargo cache. The regular workspace has no new dependency.

```sh
python3 -B scripts/compare-remote.py --chat --pair --restore-pair --shared weekend --offline 30000 --stats
python3 -B scripts/compare-remote.py --shop --basic --restore-pair --shared wal --handoff --stats
python3 -B scripts/folio.py --shared weekend --fault restore-pair
```

* **Chat.** Cut Bob's link with Ctrl+4 and queue a post. Send from Alice.
  Wait for the new mailbox position and close Alice. Press Ctrl+7 in Bob
  before his link returns. On reconnect his work should pause. Ctrl+7
  again brings back the current host and releases the post.
* **Shop.** Place an order. After the receipt and new mailbox position,
  close the first viewer. The launcher restores a stale pair and starts
  Bob with a separate outbox. Ctrl+7 returns to the current ledger. The
  interactive restore uses the startup snapshot. The automated probe
  restores the more dangerous snapshot just before confirmation.
* **Folio.** Grant both editors sync access. Cut Bob's link, edit on Alice,
  wait for publication and close Alice. Type on Bob and reconnect. The
  queued edit triggers the paired restore. The viewer keeps his draft.
  Run again without the fault flag to return to the original service.

Chat and shop use scratch data unless given `--ledger PATH`. Folio uses
`${CARGO_TARGET_DIR:-target}/folio-shared-ENGINE` or `--state DIR`. Use fresh paths for new
authorities. Changing engines selects separate local files without migration.
All servers, client simulation and the mailbox run on one computer. Restores
operate on copies. Keep the mailbox out of the service's restore set.

## What crossed the network

1. The client learns a history position and a 16-byte stamp from the
   service. The [previous experiment](remote-client-witness.md) explains
   the 64-position history and the separate receipt window.
2. A [background publisher](../crates/kui-cli/src/remote/document/shared.rs)
   sends only the 24-byte point. It coalesces pending updates. The
   [mailbox](../scripts/shared-store.rs) commits before replying, ignores
   lower positions, and freezes on conflicting stamps at its current
   position. A zero request reads the latest point. A new, empty mailbox
   returns zero. No messages, drafts, orders or operation IDs travel there.
3. The connection thread fetches the shared point before releasing the
   application connection. An unavailable or conflicted mailbox stalls
   reconnect. Local work remains possible. The document viewer sends two
   ordinary Witness records when it also has its own point. Folio negotiates
   sharing with a framed KOBS record before its existing TLS service hello.
   The app checks each point against its history before processing any
   proposed operation. Both checks must pass. Bob keeps his own evidence.
4. The current host can resume normally. The viewer only handles opaque
   observations, connection state and local bytes. Decisions about orders,
   messages and text conflicts stay in the existing apps.

This is opt-in cooperative rollback detection. A peer can ignore the check.
The loopback claims are unsigned. Any trusted publisher can stall the group
with a bad claim. The mailbox only remembers one tip and cannot establish
ancestry across arbitrary competing branches. A publisher failure, a restore
of the mailbox itself, or a race where Bob reads before publication can
leave him unaware. A long gap beyond the server history yields a hold, even
on a legitimate server. The check runs on reconnect. It cannot continuously
guard an open connection or reconstruct lost data.

For a real checkout, keep a separate authoritative order record. For stronger
protection, record an independent observation before declaring the operation
durable. That moves latency and outage risk to the commit path. For chat and
drafts, keep local editing available and gate replay. A subscription could
prefetch observations, but a cached point alone cannot tell Bob that he
has the latest publication.

## Reproduce the handoffs

```sh
python3 -B scripts/probe-shared-witness.py --engine weekend
python3 -B scripts/probe-shared-witness.py --engine wal
python3 -B scripts/bench-shared-store.py
```

The [socket probes](../crates/kui-cli/tests/document/sharing.rs) drive the
release chat and shop hosts. [Folio](../scripts/probe-shared-witness.py)
runs native headless controls with Alice's Lua worker and Bob's Rust WASM
worker over TLS. Bob disconnects on revision 1. Alice commits revision 2
and exits. Bob sends his old point and pending edit. The service switches
to revision 1 before checking. Restarting Bob verifies his draft in the
native text control. The negative control replays his exact hello against
another copy with the older mailbox point.

The app and mailbox use Kui's Lane simulator at 350 ± 35 ms each way and
256 kbps. The mailbox starts a fresh lane per direction per lookup, so the
jitter sample repeats. Viewer profile controls affect the app link. The
mailbox profile stays fixed. Representative release timings on this Mac
include the extra lookup and the first application response.

| App | weekend-db | SQLite WAL | Restored receipts with Alice's point | With only the earlier point |
| --- | ---: | ---: | ---: | ---: |
| Chat | 1.38 s | 1.39 s | 0 | 1 |
| Shop | 1.39 s | 1.39 s | 0 | 1 |
| Folio | 1.36 s | 1.35 s | 0 | 1 |

The document lookup alone took 661–666 ms. Treat these as one-run timing
examples. The shop kept exactly one order receipt on the original service.
The chat host accepted Bob's queued post on the original history. The relay
probe also restarts the mailbox, checks an unreachable socket, publishes
an older point and provokes a same-position conflict.

## Local persistence

The viewer stores chat and shop pins in the selected engine. The existing
collection outbox files remain separate. Folio stores complete recovery
snapshots on its background save thread instead of appending to the usual
incremental journal. The server ledgers and the shared mailbox still use
SQLite. The [adapter](../scripts/observations.py) isolates the private
dependency in a generated crate under target. Each engine gets one long-lived
process per local store and the same framed pipe.

[Raw measurements](remote-shared-storage.jsonl) on arm64 macOS 27.3.1,
weekend-db source at 0153bbe8 and bundled rusqlite 0.41.1. SQLite uses
synchronous FULL and fullfsync ON. weekend-db uses its default file backend.
Three runs per engine in rotating order, 100 atomic replacements per run.
Each value is a 24-byte point, optionally followed by a mostly unchanged
draft and 40 bytes of operation data. Save timings include IPC and the
commit acknowledgement. Each run kills the process immediately after the
last acknowledgement, verifies exact bytes after restart, compacts offline
and verifies again. All 27 runs passed. This tests process death. Power
failure and equivalent device durability were outside the experiment.

| Value | Engine | Save p50 / p95 (ms) | Restart + read (ms) | Bytes at kill | After clean close | Compacted |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 24 | SQLite DELETE | 9.82 / 10.12 | 3.53 | 8,192 | 8,192 | 8,192 |
| 24 | SQLite WAL | 2.97 / 3.48 | 3.88 | 457,136 | 8,192 | 8,192 |
| 24 | weekend-db | 8.99 / 10.14 | 5.04 | 1,265,664 | 1,265,664 | 32,768 |
| 2,112 | SQLite DELETE | 9.30 / 10.19 | 3.69 | 8,192 | 8,192 | 8,192 |
| 2,112 | SQLite WAL | 2.99 / 4.01 | 4.12 | 457,136 | 8,192 | 8,192 |
| 2,112 | weekend-db | 8.98 / 10.44 | 6.46 | 1,265,664 | 1,265,664 | 32,768 |
| 59,064 | SQLite DELETE | 9.08 / 10.17 | 3.80 | 65,536 | 65,536 | 65,536 |
| 59,064 | SQLite WAL | 2.99 / 3.97 | 4.63 | 926,816 | 65,536 | 65,536 |
| 59,064 | weekend-db | 9.00 / 10.07 | 6.42 | 7,000,064 | 7,000,064 | 90,112 |

**Use SQLite WAL for this local workload.** The median save cost was about a
third of weekend-db's. WAL adds sidecar files and needs checkpointing. DELETE
keeps a small footprint between transactions and costs about as much as
weekend-db per save. This comparison concerns a single local store. The
service's attached witness transaction still uses the existing DELETE mode.

weekend-db fits opaque snapshots and atomic key updates with a small Rust API.
It recovered every acknowledged value. Repeated replacement grew the file
until explicit compaction, which took 23–25 ms including process startup.
Its next useful trial would store immutable edit segments and a small head
pointer, with a bounded compaction budget. The full-replacement benchmark
doesn't evaluate its replication tools or compare against Folio's incremental
file journal. Keep synchronous pin saves off the input path in a shipping
viewer. Even a 9 ms save exceeds a frame at 120 Hz.
