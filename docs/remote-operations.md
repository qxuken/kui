# Durable operations across three Kui prototypes

This is the original unbounded experiment on `prototype/operations`. See [bounded retention and rollback](remote-receipts.md) for the current protocol.

**Can the viewer recover a write without knowing what it does?** Yes. Keep the
original decision separate from the current view. Alice can receive an accepted
receipt for her edit at r1 while the card already shows Bob’s r2.

## Shared contract

The [runner](../crates/kui-cli/src/modules/operations.rs) supplies random
128-bit IDs as 32 hex digits. One ID represents one intent. Each authority
uses the same [SQLite schema](../crates/kui-cli/src/modules/operations.sql)
in its own database. It keys an immutable receipt by `(scope, actor, op)`
and stores the original intent or its fingerprint. A receipt contains the
key, an accepted or rejected decision and an application revision. Apps
can attach a result such as an order number. The revision can be zero
when there is no row. A cursor separately describes what the reader has seen.

1. Persist the operation before sending. Keep its ID across reconnects.
2. Send the reader cursor and at most one new proposal or uncertain ID
   where the protocol supports it. A known ID returns its original result.
   Reusing it for different input cannot replace that decision.
3. Commit a new decision with its effect. Return the decision alongside the
   latest state. Clear only the matching pending operation. A lost response
   leaves the operation uncertain.

The key design question is **what does a missing receipt permit?** Only
the app can answer. The implementations share the storage contract and ID
source. Each keeps its own wire encoding, conflict policy and transaction.

| App | Recovery |
| --- | --- |
| [Chat](../addons/kit/samples/chat/main.lua) | The collection viewer sends its selected page subscription and queue head in one warm Resume. The journal epoch must match. The first snapshot includes the decision and catch-up. An unknown ID can be retried unchanged. Later writes drain in order. A cold viewer first joins to learn the journal identity. |
| [Folio](../scripts/folio.py) | Lua and Wasm keep the ID in the draft checkpoint. The host waits for storage before forwarding opaque service bytes. FOLIO/04 sends a proposal or a lookup with its cursor. A lookup for an unseen ID records a rejection so a late original cannot apply after a replacement. Disjoint edits can merge. Overlaps may need review. Receipts survive eviction from the 32-commit text window, where catch-up needs a snapshot. |
| [Checkout](../addons/kit/samples/shop/ledger.lua) | The host mints an ID when saving a quote. Confirmation commits the order and accepted receipt together. Reattach reads the current quote and receipt. An uncommitted quote still requires explicit confirmation. Ordering the same basket again creates a new ID. |

## Reproduce

Run from the repository root, one command per terminal.

```sh
python3 scripts/compare-remote.py --chat --pair --ledger target/operations-chat.sqlite --stats
python3 scripts/compare-remote.py --shop --basic --ledger target/operations-shop.sqlite --stats
python3 scripts/folio.py --drop-resume-ack
```

* In chat and shop, Ctrl+3 cycles profiles, Ctrl+4 disconnects for 12 seconds,
  Ctrl+6 arms a lost receipt, Ctrl+7 restarts the host. In chat arm Alice,
  send a post, edit it in Bob and restart the host before Alice returns.
* In the shop review a basket. Try killing before commit, then after commit
  before the receipt. Retry the same operation.
* In Folio allow sync in both windows and wait for a common revision.
  Cut both links, edit opposite ends and reconnect both. The flag drops
  the first successful reconnect acknowledgement once. Omit it to time
  ordinary convergence.

```sh
cargo test --locked -p kui-cli --features surface-wasm --test document durable_ -- --nocapture
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
uv run scripts/bench-folio-sync.py --resume --drop-ack
```

## Measurements

One local run at 350 ± 35 ms each way and 256 kbps. The simulator delays
records. It excludes Internet handshakes and packet-level retransmission.
[Raw Folio results](remote-operations-folio.jsonl) use release workers and
two headless native editors. Times end when both agree on the 59,000-byte note.

| Disjoint offline edits | Elapsed | Requests / downstream records | Application bytes |
| --- | ---: | ---: | ---: |
| Cursor then write, v2 | 2,216 ms | 5 / 7 | 538 |
| Combined with durable IDs, v4 | 757 ms | 2 / 3 | 439 |
| v4 with lost acknowledgement and retry delay | 2,058 ms | 3 / 3 | 505 |

The gain comes from combining the requests. [v3 already did this](remote-folio-resume.md)
in about 745 ms. Durable IDs add 68 bytes per write across sender and reply
including the four-byte decision revision. A single edit with peer push
went from 143 to 211 bytes. An unchanged reconnect stayed at 68 bytes for Bob.

The [socket tests](../crates/kui-cli/tests/document/operations.rs) use debug
hosts and the viewer’s simulator. From a connected socket on a restarted
host to the first useful response, chat took 818 ms for the original
receipt plus catch-up, checkout 725 ms for the saved order. These exclude
host startup, UI rendering and outage time. Killing checkout before commit
left zero orders and receipts. Killing after commit and retrying left one of
each. A fresh quote produced a second order.

## Limits

Trusted loopback only. Actors are self-declared, the shop has one local
checkout slot, and outboxes are plaintext. Chat replays the entire journal
on startup and writes synchronously. Receipts have no expiry. Restoring a
stale database could invalidate the meaning of a missing receipt. Before
using this beyond the demo, bind identities to the authority, define how
long retries are valid, and provide an explicit expired or unknown outcome.
External payments would need their own idempotency and reconciliation.
