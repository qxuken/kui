# Folio incremental notebook sync

**Question.** Can two native editors work offline and catch up by exchanging edits, while keeping collaboration out of the viewer?

**Verdict.** Yes for a shared note with a central sequencer and bounded history. Small edits and warm reconnects now cost roughly the size of the changes. Clients still need a round trip to agree with the service. A conflicting edit can take several. The first load still needs the text.

## Try the prototype

See [pending edits on reconnect](remote-folio-resume.md) for the next iteration and [client observations](remote-client-witness.md) for the current default. Run `python3 scripts/folio.py --cursor-only` to build and launch this earlier release pair. Alice runs Lua standalone. Bob runs Rust Wasm in the remote page. Use `--full-sync` for the previous protocol, or `--runtime swap` to exchange languages. The default draft directories are separate. Drafts are scoped to pack digests. Changing the guest can start a fresh draft. Use distinct `--state` directories for concurrent launches.

1. Choose **Allow sync** in both windows. The arrows under the TLS address show the last outgoing and incoming framed service records in bytes. Each direction starts at 350 ± 35 ms and 256 kbps. The profile button cycles speeds.
2. Type one ASCII character on Alice. After a pause, expect 39 B up and 32 B down for the acknowledgement. Bob should receive 72 B. Click **Cut 12s** on Bob, let Alice publish a few changes, then click **Reconnect**. The incoming size includes the missing edits.
3. Cut both links. Change different lines, then reconnect both. Watch for both versions to converge. Repeat with competing replacements of the same word to see the review controls. The enclosing page has its own connection. Ctrl+4 on Bob affects that page only.

## What travels

The [viewer and worker](remote-folio-retained.md) still use retained MessagePack turns. The [Lua](../examples/lua/folio/client/main.lua) and [Wasm](../examples/wasm/folio/guest.rs) guests implement the app's separate length-prefixed binary notebook protocol. The [launcher](../scripts/folio.py) selects matching guests and service. This prototype has no protocol negotiation across versions.

- **Resume.** FOLIO/02 sends the author's display name, last accepted notebook revision and its random 16-byte ID. The client saves that ID with the shared base and private draft. A matching head gets an empty confirmation. A known ancestor gets an ordered batch. A cold or unknown base, evicted history or a batch over 65,536 bytes gets a snapshot.
- **Write.** After the existing 320 ms idle delay, the guest computes UTF-8 byte ranges against the shared base. Each range replaces a half-open interval. All offsets in one write refer to the same base. For replacements of at least 256 bytes, the guest tries up to 32 aligned line edits and uses the smaller encoding. A change spanning distant parts of one line or changing the line count may still send the whole span.
- **Commit.** The service checks both the revision and ID, validates sorted, disjoint ranges and UTF-8 boundaries, and enforces the 60,000-byte note limit. It atomically replaces a local JSON snapshot with up to 32 recent commits and 128 KiB of inserted text. An acknowledgement identifies the accepted submission. Peers receive the ranges. The full server-side file is still rewritten per commit and deleted text can remain in history.
- **Race.** Each client can have one write outstanding. It ignores intervening peer pushes until the ordered acknowledgement or rejection. A stale write gets the missing changes from its submitted base. The guest reconstructs the shared text, merges strictly separated changes or compatible line edits, and retries against the new head. Overlap can require **Keep mine**, **Use shared** or **Keep both**. When a reply was lost, replay recognizes the first matching submitted value and author and merges later changes against that value.

The service serializes writes. This is a conservative three-way merge with a central authority. There is no guarantee of preserving intent for repeated text, overlapping edits or moved lines. Author names are demo labels. Revision IDs only identify a shared base. The server assumes a single process, a trusted state file and a loopback TLS endpoint. Power-loss durability, authentication, multi-server coordination and persistent operation receipts remain open.

## Measurements

From the repository root, use Python 3, uv, OpenSSL and Rust with the `wasm32-unknown-unknown` target. Build the runner in the same shell as the probes.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
```

Run `uv run scripts/bench-folio-sync.py --offline` for the full trace, or add `--wire-only` to skip native timing. The [driver](../scripts/bench-folio-sync.py) runs the two release workers against the TLS service and controls delivery for repeatable races. Counts include the four-byte record lengths and exclude TCP/TLS overhead, worker traffic and the outer page. Edit totals include one upload, its acknowledgement and one peer push. Warm reconnect includes the hello and response. Ten missed edits are ten one-byte insertions.

| Exchange | 2,048 B full | 2,048 B edits | 59,000 B full | 59,000 B edits |
|---|---:|---:|---:|---:|
| First join | 2,086 | 2,123 | 59,038 | 59,075 |
| One-byte edit, all three records | 6,198 | 143 | 177,054 | 143 |
| Caught-up reconnect | 2,084 | 68 | 59,036 | 68 |
| Reconnect after ten edits | 2,094 | 288 | 59,046 | 288 |
| Second offline peer joins, merges and publishes | 8,343 | 252 | 236,151 | 252 |
| First and last line changed together, upload only | 2,086 | 52 | 59,038 | 52 |

The three timing runs preceded the addition of the live byte counters. The separate offline trial below includes those counters. The native trace uses two headless Kui editors, their real worker processes, storage, TCP/TLS broker and the same simulator as the demo. Both use the standalone test shell. The outer page and GPU presentation are excluded. The simulator schedules framed records after the real loopback handshake. Times below are milliseconds, medians of [three runs](remote-folio-sync.jsonl) on arm64 macOS. The clock for acknowledgement starts immediately after native text input and includes the debounce. Reconnect starts after pressing the reconnect button and ends at worker acceptance.

| Writer timing | 2,048 B full | 2,048 B edits | 59,000 B full | 59,000 B edits |
|---|---:|---:|---:|---:|
| First join | 746 | 755 | 2,531 | 2,535 |
| Input to acknowledgement | 1,233 | 1,104 | 4,794 | 1,109 |
| Caught-up reconnect | 751 | 688 | 2,533 | 690 |

In a [separate native trial](remote-folio-sync-offline.jsonl) both editors cut their links at revision 2, changed opposite ends of the note, checked their private text, and reconnected together. Each editor verified the exact merged Unicode text in the native buffer and worker at revision 4. The slower of the two reconnect-to-convergence intervals went from **13.24 s to 2.21 s** for 59,000 bytes and **2.56 s to 2.20 s** for 2,048 bytes. These are single observations. The simultaneous write race still takes about three round trips, including the rejected submission and retry.

The controlled worker trace also exercised a lost acknowledgement followed by more typing, a peer commit and service restart. Replay preserved both authors' changes. Same-position edits required review. Selecting the shared version converged without another write. A 33-commit gap, a replay too large for one record and a different base ID with the same revision all took the snapshot path. The 33-commit case kept an unsent local change.

The largest remaining latency cost for short notes is the number of exchanges. A follow-up could send pending edits together with the resume cursor. Keep the existing explicit conflict path and measure the fresh rejection and lost-ack cases before adopting that change.
