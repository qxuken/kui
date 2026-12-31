# Folio on the document ABI

The launcher now defaults to [retained workers](remote-folio-retained.md). Pass `--stateless --full-sync` to reproduce this earlier experiment.

**Can a Lua reducer and a Rust Wasm reducer use the same native UI, draft storage and sync grant?** Yes for this editor. One child-side adapter produces the same document types as [Preferences](remote-unified.md). Both runtimes use the same viewer broker to authorize and commit effects. The app still owns its collaboration protocol and merge policy.

## Try the pair

Run `python3 scripts/folio.py --stateless --full-sync` with Python 3, OpenSSL and a Rust toolchain with `wasm32-unknown-unknown`. Alice runs Lua standalone. Bob runs Rust Wasm inside a remote page. Both use the same [document](../examples/lua/folio/client/document.json). The launcher builds the release CLI, starts a local TLS notebook service, and puts separate private drafts and the shared notebook under `${CARGO_TARGET_DIR:-target}/folio-documents`. Use `--state PATH` for a fresh notebook.

1. Click **Allow sync** in each editor and wait for both to show **In sync**. Each starts with its own 350 ± 35 ms one-way delay at 256 kbps. Click the rate to cycle profiles.
2. Click **Worker** on Bob to add 120 ms to each turn. Revoke sync and edit the same line differently in both windows. Alice can publish. Bob should show a private, locally saved draft.
3. Allow sync on Bob again. Resolve the conflict with **Keep both**. Verify both the text and the revision in Alice.
4. **Cut 12s** disconnects the editor service. Ctrl+4 in Bob's window cuts only the enclosing page. Try both separately. Reopening a saved draft starts with sync off.

Use `--runtime swap` to exchange runtimes, `--only embedded` to launch Bob alone, or `--abi 2` for the [previous worker](remote-semantic-workers.md). The default reply encoding is `--codec msgpack`. Other choices are `compact`, `protobuf` and `minimal`. Changing codecs keeps the pack identity stable. Changing runtimes or ABIs creates a different private draft namespace.

## What changed

- The two packs embed identical document bytes. The child loads a real `kui_document::Node` tree, binds text and conditionally shows a conflict group. Edit and button actions use numeric IDs. The viewer materializes native controls with the same `Mount` used for remote documents. It keeps the live text overlay, caret, selection, scroll, resizing and a trusted permission bar.
- The [adapter](../crates/kui-cli/src/remote/document/reducer.rs) takes a turn containing an optional document request, context, checkpoint and incoming service data. It translates to the existing reducer tick internally. Lua and Wasm keep their original reducer implementations, including the Wasm inner ABI 2 export. ABI 3 is the **worker process boundary**. The general Preferences Lua runner and this reducer have different lifecycle adapters.
- Each proposal pairs a full snapshot or ordered document patch with a checkpoint, volatile session bytes, optional outbound record, deadline and action revision. The broker discards superseded proposals before applying either the view or its effects. The next request identifies the last accepted snapshot. A mismatch forces a fresh full view. Local edits enter a separate recovery file immediately, even while a worker is busy.
- The [broker](../crates/kui-cli/src/remote/document/components.rs) owns private storage and a revocable TLS connection. Packs receive neither paths nor sockets. The page can host an installed pack but receives no editor content. The sync service continues to speak Folio's original protocol. The local page is a separate loopback document server.
- This is a trusted prototype for one editable text binding plus commands. The viewer still has editor sizing and save-status conventions. The effects are a bounded proposal with one checkpoint and at most one outgoing record per turn. They do not guarantee atomic delivery across disk and network. The broker and worker use independent lifetimes.

In the interactive release trial, Bob revoked sync at revision 1. Alice published revision 2. Bob restored sync, reviewed the conflict and kept both texts while his page was offline. Both editors showed the merged text at revision 3 before the page reconnected. A separate replay checked 25 transitions across both old and both new workers. Both new runtimes recovered a pending edit into the native control after the test killed its viewer.

## Cost of the document boundary

From the repository root, use Python 3, uv, OpenSSL and Rust with the `wasm32-unknown-unknown` target. Build the runner in the same shell as the probes.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
```

Run `uv run scripts/probe-folio.py --document` and `uv run scripts/bench-folio.py 3 --compare` after building. The [42 raw editor runs](remote-folio-document-editor.jsonl) use the same executable, native headless Drive, 180 paced frames, 90 Unicode edits, real worker processes and private draft writes. Sync is off to isolate the worker. These are medians of three runs per case, with order reversed in the middle run. Input covers event handling through frame construction. Frame time covers the frame call. Neither includes physical display latency or GPU presentation. CPU is percent of one core. RSS is sampled per process and includes shared pages.

| Runtime and ABI | Input p50 / p95 ms | Frame p50 / p95 ms | Worker CPU | Viewer CPU | Worker / viewer RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Lua 2 | 0.452 / 0.599 | 0.356 / 0.531 | 0.249% | 6.116% | 8.03 / 16.00 |
| Lua 3 MessagePack | 0.467 / 0.740 | 0.383 / 0.673 | 0.409% | 6.134% | 8.90 / 16.42 |
| Rust Wasm 2 | 0.418 / 0.639 | 0.330 / 0.508 | 0.277% | 5.809% | 13.12 / 16.08 |
| Rust Wasm 3 MessagePack | 0.323 / 0.571 | 0.313 / 0.534 | 0.421% | 5.540% | 13.92 / 16.53 |

Every normal trace accepted 90 edits. With the artificial worker delay, the median trace discarded 23 superseded replies, settled once, and preserved the native text through every frame. Delayed ABI 3 input p95 was 0.502 ms for Lua and 0.380 ms for Wasm. Scheduling and other desktop activity affect these small numbers. The Wasm result alone does not demonstrate a speedup.

## Reply codec experiment

All ABI 3 requests use named MessagePack. Replies either use the general document or specialize text assignments as paths plus strings. The three specialized encoders share a schema. Structural updates and initial trees use the general MessagePack body inside their envelopes. This compares **local replies**. It does not change the network protocol. All counts include the pipe length prefix.

| Encoding | 90 requests, B | 90 replies, B | Total, B |
| --- | ---: | ---: | ---: |
| ABI 2 | 374,367 | 381,240 | 755,607 |
| ABI 3 named MessagePack | 384,177 | 386,622 | 770,799 |
| Compact MessagePack | 384,177 | 375,540 | 759,717 |
| [Protobuf](../crates/kui-cli/src/remote/document/reducer/update.proto) | 384,177 | 374,912 | 759,089 |
| [Minimal v1](../crates/kui-cli/src/remote/document/reducer/codec.rs) | 384,177 | 374,707 | 758,884 |

The custom format saves 205 bytes over Protobuf for all 90 edits. Its `KMN1` marker selects a fixed order of unsigned varints, little-endian wake time, length-prefixed blobs and bounded property paths. Unknown versions fail. Protobuf has numbered fields and the compact MessagePack variant uses positional tuples. Keep named MessagePack for now. The larger opportunity is to avoid shipping the entire accepted checkpoint back to the worker and echoing the full text on each edit.

### One-byte edit as the note grows

`uv run scripts/bench-folio-pipe.py` alternates the last byte of a private single-word note. It measures the pipe write through reading the complete reply, including the reducer and child-side encoding. Request construction, viewer decode, disk, frame pacing and network are excluded. The [raw size sweep](remote-folio-document-pipe.jsonl) has 20 warmups and 500 timed turns per case, or 200 for the largest note. Byte counts are for the final turn and include both directions. Varint widths can change during a run.

| Note bytes | ABI 2 bytes | ABI 3 named bytes | Compact bytes | Protobuf bytes | Minimal bytes | Lua p50 µs, old → named | Wasm p50 µs, old → named |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 | 339 | 504 | 385 | 373 | 374 | 19.5 → 16.1 | 9.9 → 18.2 |
| 2,048 | 8,403 | 8,572 | 8,453 | 8,443 | 8,442 | 37.0 → 44.8 | 29.9 → 35.4 |
| 60,000 | 240,211 | 240,374 | 240,256 | 240,252 | 240,249 | 330.1 → 393.9 | 539.0 → 623.2 |

A 60,000-byte local change sends the prior checkpoint and new text, then returns the replacement checkpoint and the whole bound string. That accounts for four copies. This is **local IPC traffic**. The service protocol debounces writes separately. A follow-up could retain accepted state in the child and send a text range plus replacement with a base revision. Preserve the viewer's independent pending draft and request a full snapshot after a crash or base mismatch.
