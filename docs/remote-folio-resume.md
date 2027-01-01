# Folio reconnect with pending edits

These measurements describe FOLIO/03 on `prototype/folio-resume`. The current launcher uses FOLIO/06 with [bounded receipts](remote-receipts.md) and [client observations](remote-client-witness.md). The commands below exercise today’s reconnect behavior. The original byte counts describe FOLIO/03.

Can two offline editors agree in one round trip? **Yes, for disjoint pending edits on a retained base.** The experiment combines a reconnect cursor and one proposed change in each client's first application record. The [previous incremental protocol](remote-folio-sync.md) already sent small edits. Most of the time saved here comes from removing sequential requests.

## Try it

Run `python3 scripts/folio.py` for the release pair. Alice runs Lua standalone and Bob runs Rust Wasm embedded in a remote page. Both use the existing retained MessagePack worker ABI. The viewer still relays opaque service records.

1. Choose **Allow sync** on both editors. Wait until both show the same revision.
2. Click **Cut 12s** on both. Insert a character at the beginning on Alice and at the end on Bob. Click **Reconnect** in both windows. Expect two new revisions and both changes. The TLS row shows the last record size in each direction.
3. Repeat with competing replacements of one word. The second editor should offer review. The order depends on which request reaches the service first.
4. Launch with `--drop-resume-ack` to cut the first connection that submits a successful reconnect edit, after persistence and before its reply. Try a single offline insertion. Wait for automatic recovery. The service log should show one commit and a receipt lookup. Use `--cursor-only` for FOLIO/02 and `--full-sync` for the original whole-note comparison. Give simultaneous launches distinct `--state` directories.

## One application round trip

Suppose Alice and Bob are offline at revision 2. Alice adds α at the start and Bob adds 界 at the end. The service receives Alice's packet first.

| Step | Alice | Service | Bob |
|---|---|---|---|
| Upload | Sends cursor 2 and insertion | Receives both independently | Sends cursor 2 and insertion |
| Commit | | Accepts Alice at 3. Shifts Bob's offset by two UTF-8 bytes and accepts him at 4. | |
| Download | Receives receipt 3 and push 4 | Queues three outgoing records in total | Receives one combined receipt and replay through 4 |

Neither guest sends a follow-up write in this race. The earlier client gets two ordered records in the same return trip. The server never waits for another participant. With staggered reconnects the first client naturally waits for the second client's changes. A real remote TCP/TLS connection also has setup costs.

## Recovery rules

- A clean reconnect sends the existing revision and 16-byte base ID. A dirty reconnect appends `+` and up to 32 ranges in the original base's UTF-8 byte coordinates. Private drafts without a shared base first fetch the shared note. Review and size restrictions remain in effect.
- The [service](../scripts/folio.py) translates each range across each retained commit in order. It shifts a range by the byte length changes strictly before it. Touching or overlapping ranges, oversized results and unavailable history leave reconciliation to the guest. If the proposed write succeeds, existing peers receive the change against their current head.
- An ordinary acknowledgement confirms the submitted text. A combined acknowledgement carries the replay from the original base, including the accepted edit. The [Lua](../examples/lua/folio/client/main.lua) and [Rust Wasm](../examples/wasm/folio/guest.rs) guests merge any typing since submission using the submitted text as their common ancestor.
- A checkpoint with an unconfirmed submission sends `?` with the cursor. The saved history doubles as a receipt log. A transformed commit stores the original base ID alongside its immediate parent. A positive lookup returns the current replay. A known base with no matching commit allows normal reconciliation and retry. An expired, uncertain receipt goes to review if the drafts differ. Repeating the identical original proposal against retained history returns the outcome without another commit.

This assumes a single writer per demo identity and one outstanding submission per base. The receipt key is the actor name and original base ID. Display names cannot authenticate users or disambiguate multiple devices. The service retains up to 32 commits and 128 KiB of inserted text. A replay over one 64 KiB record uses a snapshot. A production design needs a durable device and operation identity, authenticated notebook scope before uploading a draft, and explicit receipt retention. This prototype assumes a trusted loopback service and atomic file replacement. It gives no power-loss or general exactly-once guarantee.

## Measurements

From the repository root, use Python 3, uv, OpenSSL and Rust with the `wasm32-unknown-unknown` target. Build the runner in the same shell as the probes.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
```

Run `uv run scripts/bench-folio-sync.py --resume --drop-ack` to compare both incremental protocols, or `uv run scripts/bench-folio-sync.py --resume --wire-only` for controlled delivery and failure cases.

The [driver](../scripts/bench-folio-sync.py) uses two release workers and two native headless editor shells with the real broker, private storage and the same simulator as the interactive pair. Each direction has 350 ± 35 ms delay and 256 kbps. The simulator schedules whole service records after the loopback TLS handshake. The outer page and GPU are excluded. Each editor checks its local text while cut, then verifies the exact merged text in the native buffer and worker at revision 4. Each timing uses the slower of the two intervals from reconnect to convergence.

Median reconnect-to-convergence times in milliseconds across [three runs per case](remote-folio-resume.jsonl) on arm64 macOS. The last column compares the two clean runs with concurrent changes.

| Note | Cursor first | Cursor + edits | Cursor + edits, lost reply | Time saved |
|---|---:|---:|---:|---:|
| 2,048 B | 2,202.6 | 749.4 | 2,035.6 | 66.0% |
| 59,000 B | 2,211.4 | 745.3 | 2,044.4 | 66.3% |

The two clients together went from five requests and seven downstream records to **two requests and three downstream records**. The trace counted 534–538 bytes with separate writes and 300–303 bytes with combined writes. Counts include four-byte record prefixes and exclude transport headers. Arrival order changes which author's name is repeated. An unchanged reconnect remains 68 bytes for Bob. An ordinary one-character edit remains 143 bytes across sender and peer.

The lost-reply trace drops the second writer's connection after revision 4 is persisted. Recovery includes closed-socket detection and the existing one-second retry delay. Both editors verify revision 4. The only extra application request is a receipt query. A silent connection that never closes would need a separate timeout policy.

Additional controlled traces lost both direct and transformed acknowledgements, submitted edits during the first round trip, restarted the service, repeated an old proposal after a peer edit, cut before sending, and expired a receipt. Both guests preserved newer typing. A repeated accepted proposal left the revision unchanged. The expired case required review. The live write and cold load paths are unchanged.

**Design takeaway.** A reconnect can carry both what the client knows and what it wants committed. Keep the fast path narrow. It works when the service can prove the two changes are separate and can answer a later question about whether it already accepted the write.
