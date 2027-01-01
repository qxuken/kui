# One Preferences document in three places

**Share the view and action contract. Keep I/O and lifecycle choices at the mount.** The original [Preferences app](../addons/kit/samples/preferences) runs unchanged. Its Lua model, validation and handlers have a single owner in each window. The native viewer expands Kit controls, handles text, scroll, hover and layout, and reconciles speculative values with the owner's replies.

## Try it

Run `python3 scripts/preferences.py` at the repository root. It builds a release viewer and opens three independent copies. Each saves to its own TOML file under `${CARGO_TARGET_DIR:-target}/preferences-demo`. Use `--state PATH` for a new workspace or `--only server`, `--only local` or `--only embedded` to run just one.

| Window | App logic | What to try |
| --- | --- | --- |
| Server | Original app in a headless Kui runner | Cut the link while editing Device name. Type a new name. The draft replays on reconnect. Navigation, validation and Save need the server. |
| Local worker | Same modules in a child process over pipes | Switch sections, edit, validate and save with no server. |
| Embedded worker | Same child inside a [remote workspace](../examples/lua/preferences-page/main.lua) | Ping host, cut the page link, switch sections and save. Ping stops during the cut. The local app remains live and survives the page reconnect. |

The remote paths start at 350 ± 35 ms each way and 256 kbps. Ctrl+3 cycles link profiles, Ctrl+4 closes the socket for 12 seconds, Ctrl+5 toggles speculative controls for the remote document. Change the starting profile with `--latency`, `--jitter` and `--kbps`. The standalone worker and the embedded child have no simulated network between their own controls and handlers. All three can use real native input while a reply is pending.

## The shared boundary

1. The [host](../crates/kui-cli/src/remote/document/host.rs) captures the Lua view before Kit expansion. It retains each handler's message template and emits a [Node](../crates/kui-document/src/lib.rs) with properties, child groups and opaque actions. Bindings describe the immediate local value and its corresponding event field.
2. The viewer asks for a document. The owner returns a full snapshot and then ordered deltas against the previous published snapshot. An invocation carries an action ID, typed event data, a sequence and a timing stamp. The owner checks it against the current registry, updates the model and returns the acknowledged sequence with the resulting view.
3. A single [viewer implementation](../crates/kui-cli/src/remote/document/viewer.rs) applies patches and overlays pending edits. The embedded instance has its own registry, queue, decoder and revision history. A page can place a preinstalled pack by name. Its placeholder receives no child settings or events. The server never distributes Lua.
4. The socket uses explicit frame credit and reconnects with a fresh base. The [worker](../crates/kui-cli/src/remote/document/worker.rs) uses one in-flight request with a bounded queue, a process watchdog and a wake on reply. Its first pipe record contains the locally supplied pack. The [Lua adapter](../crates/kui-cli/src/remote/document/host/local.rs) provides a restricted module loader and a settings slot. The demo pack requests `storage.private` and the launcher supplies one file via `KUI_DOCUMENT_CONFIG`.

## What saves bytes

Run `uv run scripts/probe-preferences.py`. It drives the release server and worker, compares saved settings and reopens the worker to verify persistence. It varies the codec and patch support independently. Below are single-run server-to-viewer or worker-to-viewer record sizes in bytes, including framing. Session IDs, handler numbering and timestamps can move compressed results slightly. No handshake, requests, transport headers, pack installation or rendering time are counted.

| Encoding and edit support | Open | First edit | Next edit | Toggle | Save |
| --- | ---: | ---: | ---: | ---: | ---: |
| JSON + zlib, original | 2,304 | 2,129 | 1,920 | 1,965 | 2,411 |
| MessagePack + zlib, original | 2,118 | 2,021 | 1,839 | 1,863 | 2,211 |
| JSON + zlib, named slots | 2,285 | 713 | 158 | 409 | 2,403 |
| MessagePack + zlib, named slots | 2,118 | 663 | 142 | 361 | 2,210 |
| Worker MessagePack, named slots, uncompressed | 7,305 | 1,314 | 195 | 581 | 7,485 |

The initial raw payload fell from 9,980 to 7,297 bytes. Compression captures much of the same redundancy. The larger win came from [patching named child groups](../crates/kui-cli/src/remote/document/patch.rs). Updating the device name used to replace both panes of the split. A subsequent edit now changes one leaf. The first edit also adds dirty indicators and buttons. Save still causes a large replacement when the toast changes the tree shape. A useful next experiment is a bounded child-list splice.

The launcher uses `kui connect --mode document --binary` for both remote pages. Pass `--json` to the launcher for the previous wire behavior. Bare document connections still default to JSON. The first request pins the encoding per connection. `KMB1` marks uncompressed MessagePack and `KMZ1` marks zlib-compressed MessagePack. Both use named fields and the existing little-endian length prefix. `FollowSlots` opts into the new edit operation. Old `Follow` peers keep receiving the old patch set. The binary option requires an updated host. Keep JSON for inspection and compatibility while measuring codec CPU and allocations before making a default change.

## Scope

This proves the common UI contract for a Lua document worker (experimental ABI 3.0). [Folio's existing ABI 2](remote-semantic-workers.md) still handles its Lua and Wasm state proposals and effects. The [Folio follow-up](remote-folio-document.md) adapts both Lua and Wasm reducers to the document contract. The adapter implements a subset of runner services. Folder browsing still needs a picker capability. Worker restarts restore saved settings only. The example uses trusted local packs and loopback TCP. Process separation and a restricted Lua environment alone do not establish a production sandbox. Embedded menus and styling still share a native window.
