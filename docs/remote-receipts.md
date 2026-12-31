# How much history does a safe retry need?

This describes `prototype/receipt-window`. The [client witness experiment](remote-client-witness.md) also restores the server database and its witness together.

A lookup can prove **no decision committed** while the service still has
a complete record of the relevant interval. It cannot prove whether the
request packet reached the server. Once history has gaps, an absent ID
alone cannot distinguish a lost request from a forgotten decision.

## Run the experiment

Run each command separately from the repository root. The default limit
is 64 decisions per database. These runs deliberately force expiry or rollback.

```sh
KUI_RECEIPT_LIMIT=0 python3 scripts/compare-remote.py --chat --pair --rollback --stats
KUI_RECEIPT_LIMIT=0 python3 scripts/compare-remote.py --shop --basic --rollback --stats
python3 scripts/folio.py --fault rollback
```

* **Chat** — Press Ctrl+6 in Alice and send a message. Bob sees it.
  Alice loses the receipt and reconnects after 12 seconds. The server
  has one post. Alice gets a reviewable local attempt instead of an automatic
  resend. Use Ctrl+7 after a write to switch to the startup snapshot. The
  status should say writes are paused. Ctrl+7 again restores the current host.
* **Checkout** — Review a basket, then choose **After commit, before receipt**.
  The restarted host verifies the order from the permanent orders table.
  **Retry same operation** keeps the count unchanged. Ctrl+7 switches to a
  stale copy and removes confirmation controls. Press it again to return.
* **Folio** — Allow sync in both windows. Wait for a common revision,
  cut the links, edit and reconnect. The first successful reconnect proposal
  commits, loses its reply and triggers a switch to a pre-commit backup.
  Drafts remain local. Relaunch without the fault to use the live database.
  Use `--fault unseen` for a cut before processing. For expiry, use
  `KUI_RECEIPT_LIMIT=0 python3 scripts/folio.py --drop-resume-ack`.

The document launcher uses temporary storage unless given `--ledger PATH`.
Folio now defaults to `${CARGO_TARGET_DIR:-target}/folio-witness`. Use `--state PATH` for a disposable notebook. Rollback simulation operates on
copies. The live database is preserved. In chat and shop Ctrl+3 cycles
profiles and Ctrl+4 cuts the link. Folio has equivalent on-screen controls.

## Decision rule

The [shared SQLite code](../crates/kui-cli/src/modules/receipt_window.sql)
tracks the last decision number H and the last discarded number F.
After a decision it sets F to the greater of its old value and H minus
the limit. Raising the limit cannot recover missing history. The operation
includes the last observed H at creation, called I, plus its random ID.
The service checks continuity before considering an operation.

| Evidence | Result | Action |
| --- | --- | --- |
| Database stamp differs from the witness | Rollback or missing history | Pause writes, retain local work |
| Matching retained receipt | Accepted or rejected | Return original decision and current state |
| No receipt and F ≤ I ≤ H | Unseen as of lookup | The app may retry safely or close that ID |
| No receipt and I outside that range | Unknown | Check domain records or ask for review |

Any earlier decision for this ID would have had a number greater than I.
If F ≤ I, every such decision is still present. This also explains why
the equality case is safe. A positive lookup wins even for a very old I.
The service applies the same check to delayed submissions as to lookups.

* [Chat](../addons/kit/samples/chat/main.lua) keeps one current state per
  changed row, including reactions. A bounded decision cache can disappear
  without changing the archive. The generic collection viewer stamps IDs,
  checkpoints the queue, and understands expired and paused states. An
  unseen ID is retried unchanged. A late copy still goes through deduplication.
* [Folio](../scripts/folio.py) sends an eight-byte counter with proposals,
  queries and state replies in FOLIO/05. N closes an unseen ID with a
  rejection before the worker submits a replacement. E requires explicit
  review, even when local and shared text look identical. B holds the
  draft and pending ID. The viewer still transports opaque worker records.
* [Checkout](../addons/kit/samples/shop/ledger.lua) has stronger evidence.
  A unique order for the immutable quote proves acceptance independently
  of receipt retention. A verified unplaced quote requires confirmation.
  A database mismatch blocks even this inference.

The witness is a single random commit stamp in an attached SQLite file.
The same rollback-journal transaction updates application state, receipt,
pruning boundary and stamp. Quote changes also advance the stamp.
The simulator restores only the main database. A missing witness on an
initialized database also pauses writes.

## Measurements

Single loopback runs with 350 ± 35 ms each way and 256 kbps. Folio uses
release Lua and Wasm workers with two native headless editors. The fault
run checks both editor buffers and saved drafts, waits another debounce
interval and checks that uncertain writes were not resubmitted.

| Folio scenario | Slower client | Application bytes |
| --- | ---: | ---: |
| 59,000 B, cursor then write | 2,208 ms | 534 |
| 59,000 B, combined reconnect | 788 ms | 476 |
| 59,000 B, retained decision and lost reply | 2,058 ms | 553 |
| 2,048 B, cut before processing, then convergence | 2,844 ms | 691 |
| 2,048 B, immediate expiry, both drafts held | 2,066 ms | 492 |
| 2,048 B, rollback, both drafts held | 2,038 ms | 274 |

The last two rows measure time to display uncertainty. Neither implies
convergence. In the expiry run the first proposal committed, its reply
was dropped, and the other proposal was already outside the interval.
Both got E. A one-character edit plus peer push rose from 211 to 235 B.
See [normal runs](remote-receipt-timing.jsonl), [fault runs](remote-receipt-faults.jsonl)
and the [unbounded comparison](remote-operations.md).

The [document socket probes](../crates/kui-cli/tests/document/operations.rs)
use the viewer's simulator and debug hosts. Chat reported expiry in 836 ms
and rollback in 822 ms. Checkout rebuilt a receipt in 728 ms and paused
after rollback in 709 ms. These timings exclude restart and rendering.

```sh
cargo test --locked -p kui-cli --features surface-wasm --test document durable_ -- --nocapture
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
uv run scripts/bench-folio-sync.py --resume --drop-ack
uv run scripts/bench-folio-sync.py --resume --window-faults
```

## Limits

This bounds receipt count. Domain data, pending drafts and SQLite file
allocation have different lifetimes. A busy actor can exhaust the shared
window for everyone. The simulator trusts the clients and uses one writer
per database. An authenticated deployment needs to bind the ID, actor,
authority and issue point, and provision a witness outside the rollback
domain. Restoring both files together to the same old state can erase
all local evidence. There is no external payment service in the demo.
