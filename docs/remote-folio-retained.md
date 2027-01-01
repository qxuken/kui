# Retained Folio workers

Can the native viewer keep typing through a worker death while steady-state edits cost roughly the size of the change? **Yes in this prototype.** The viewer owns the visible buffer and the authoritative recovery checkpoint. The child keeps a cache it can lose. The [first document experiment](remote-folio-document.md) is the baseline. Both modes use named MessagePack.

## Try it

The [incremental notebook sync](remote-folio-sync.md) trial led to the current [witnessed reconnect](remote-client-witness.md). To reproduce this whole-note baseline, run `python3 scripts/folio.py --full-sync --state target/folio-retained` from the repository root. It builds the release viewer with Wasm support and starts a local TLS notebook service. Alice runs Lua standalone and Bob runs Rust Wasm inside a remote page. The launcher requires Python 3, OpenSSL and the Rust wasm32-unknown-unknown target.

1. **Allow sync** on both clients and wait for the same revision. Each link starts at 350 ± 35 ms one way and 256 kbps. Click the profile to change it.
2. Click **Kill on edit**, then type. The supervisor kills the child after it computes the next edited view and before the viewer receives the proposal. Keep typing. The number beside the button counts restarts. The native control stays mounted.
3. Revoke sync on Alice and repeat the crash. Bob should see nothing new. Grant again and check the new shared revision. **Cut 12s** interrupts editor sync. Ctrl+4 on Bob cuts the page separately. Click **Worker** to simulate an extra 120 ms of processing delay.

Use `--stateless` for the earlier full-checkpoint MessagePack path or `--runtime swap` to exchange languages. Keep a separate state directory for each simultaneous launch. The previous ABI and comparison codecs are still available with their original stateless behavior.

## Protocol

- A [worker](../crates/kui-cli/src/remote/document/reducer/retained.rs) retains one accepted and one proposed revision. Its input names a base. Naming the proposal accepts it. Naming the prior revision supersedes the proposal. Unknown bases fail and trigger a fresh seed. Worker revisions and notebook revisions are independent.
- The viewer derives one UTF-8 byte range and replacement from the native text and the last accepted view. It checks character boundaries. Independent edits coalesced into a single turn can span a larger range. A reply patches the projected view, so unchanged submitted text needs no echo. Worker corrections and remote updates can still replace the value.
- The worker returns changes to the opaque checkpoint. The viewer checks the input generation, grant and base before committing. A disconnected service loses its volatile session. Recovery seeds a new child with the accepted checkpoint and any newer local text. The viewer retries once automatically. Repeated failure exposes a manual restart.
- The asynchronous [journal](../crates/kui-cli/src/remote/document/checkpoint.rs) computes its own deltas against the last completed write. Each record includes a base, checkpoint changes, text changes and a pending flag. A save can supersede intermediate saves. Compaction replaces the file on the next write after 128 records or 1 MiB. A partial final record is ignored and removed at the next append. Old KED2 files can seed the new journal. Old text can remain on disk until compaction.
- This is a process-crash experiment. A whole-viewer kill can lose edits that have not reached a completed save. The journal does not promise power-loss durability, corruption repair or concurrent writers. A fresh viewer starts with sync disabled.

## Results

From the repository root, use Python 3, uv, OpenSSL and Rust with the `wasm32-unknown-unknown` target. Build the runner in the same shell as the probes.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
```

```sh
uv run scripts/probe-folio.py --retained
uv run scripts/bench-folio.py 3 --retained
uv run scripts/bench-folio-pipe.py --retained
```

The [24 headless editor runs](remote-folio-retained-editor.jsonl) use the same native Drive harness, 180 paced frames at 60 Hz, 90 Unicode edits and private storage. Networking is off during timing. Values are medians of three runs per runtime, mode and delay on arm64 macOS. IPC counts both directions including lengths, excluding startup. File bytes count successful application payloads including compaction, excluding filesystem metadata and physical write amplification.

| Trace | Stateless | Retained | Reduction |
| --- | ---: | ---: | ---: |
| Worker traffic | 770,799 B | 30,739 B | 96.0% |
| Recovery writes | 557,877 B | 16,465 B | 97.0% |
| Worker traffic with 120 ms delay | 224,324 B | 12,190 B | 94.6% |
| Recovery writes with delay | 367,628 B | 5,543 B | 98.5% |

| Runtime | Input p95 ms | Frame p95 ms | Viewer CPU | Worker CPU | Viewer / worker RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Lua stateless | 0.656 | 0.580 | 6.51% | 0.47% | 16.36 / 9.09 |
| Lua retained | 0.614 | 0.588 | 4.08% | 0.44% | 16.55 / 9.18 |
| Wasm stateless | 0.579 | 0.577 | 6.60% | 0.45% | 16.49 / 14.09 |
| Wasm retained | 0.672 | 0.614 | 4.42% | 0.49% | 16.66 / 14.19 |

CPU is a percentage of one core. Input measures event handling through frame construction, excluding GPU presentation. The byte savings are clear. Input latency varied in both directions. With a 120 ms delay the retained input p95 was 0.572 ms for Lua and 0.546 ms for Wasm. The median delayed run superseded 23 proposals and accepted the final one. The driver checked the native text and viewer binding on every frame.

The [pipe sweep](remote-folio-retained-pipe.jsonl) replaces the final byte of a private single-word note. Counts are for the last turn. Timings cover writing a prebuilt request through reading the full reply. This excludes viewer diffing, decode, disk and drawing. Each case ran 20 warmups and 500 timed turns, or 200 for the largest size.

| Note | Round trip bytes, old → retained | Lua p50 µs | Wasm p50 µs |
| ---: | ---: | ---: | ---: |
| 32 B | 504 → 315 | 33.9 → 34.8 | 40.2 → 39.5 |
| 2,048 B | 8,572 → 323 | 49.9 → 49.8 | 49.6 → 37.4 |
| 60,000 B | 240,374 → 316 | 841.5 → 292.6 | 996.2 → 511.0 |

The child adapter still builds full inputs for the original Lua and Wasm reducers. Computing the changed range and scanning the note for word counts still cost time proportional to note size. Folio's independent service protocol still sends debounced whole-note writes. These gains apply to **local process traffic and recovery writes**.

## Failure results

In the live pair, Bob's Wasm child died before returning an edit. Its replacement reconnected and published revision 2 once. Alice's Lua child died twice with permission revoked. The draft remained private until regrant. Both clients converged on the same Unicode text at revision 3.

The automated replay compared both retained runtimes against the old reducers for 25 transitions, including conflict, reconnect, stale writes and size limits. Separate tests killed the viewer after a pending save and appended a truncated record. Both editors recovered the pending text. The worker-kill trace preserved every edit through a single restart and a final cold reopen. The first accepted replacement frame came 51.1 ms after the triggering edit in Lua and 52.4 ms in Wasm. These are individual 60 Hz trials, including scheduling, with native editing available during recovery.
