# What can a local surface do?

[Run the release shop](../addons/kit/samples/shop/README.md#fly-inside-the-shop)
with `python3 scripts/compare-remote.py --shop --transport --stats`. This is a
trusted, loopback prototype. It tests whether the guest, its permissions and
the connection can have independent lifetimes. They can. A network reconnect
replaces the page. Stop ends the guest session. Only an approved save outlives Stop.

**Update.** [The worker follow-up](remote-worker.md) moves the packed
guest into a child process, measures input latency and tests QUIC streams.
The original in-process implementation remains available with `--inline-guest`.

The [design draft](remote-design.md) separates app placement from connectivity and exercises a local Wasm pack with and without a document.

## The pack is local

The launcher builds a regular `.kui` archive. In the original release run the game,
sprites, config and manifest together weighed **5,572 bytes** compressed.
The page names `Solar-Shift`. Only the viewer decides which local bytes
satisfy that name. No Lua, Wasm or game assets traverse the shop connection.
The signed, downloadable [presentation resources](remote-assets.md) remain
separate. This game pack is unsigned. Its digest identifies bytes, with no
proof of authorship.

1. The [loader](../crates/kui-cli/src/remote/document/surface.rs) snapshots
   up to 8 MiB, hashes it and reads the 8 KiB maximum
   [manifest](../examples/lua/apps/solar-shift/surface.json) as data.
   It never evaluates the ordinary pack metadata. The legacy directory
   mapping is trusted development mode with pointer and images only.
2. The pack format, mapped ID and runtime must match. The guest specifies
   its minimum surface ABI. Require the same major and a supported minor.
   Today only `lua-source` with surface 1.0 works. An unknown required
   permission or incompatible runtime leaves an unavailable slot and a
   usable shop. An unsupported optional request yields no API.
3. The [viewer-owned UI](../crates/kui-cli/src/remote/document/surface.lua)
   describes access before starting the guest. Decline runs nothing.
   Play without saves starts a fresh game. Allow saves & play adds a
   single private slot. Hide pauses the game. Stop discards the guest,
   releases its images and invalidates even retained save functions.
4. The text entry point is `app/main.lua` (256 KiB max). The current Lua
   adapter calls optional `init`, optional `update` and required `view`.
   Drawing, frame requests, size, scale and local elapsed time are baseline.
   The adapter supplies optional services through handles or functions.

The save is one replaceable 1 KiB blob, no pathname argument. The launcher
stores it in `${CARGO_TARGET_DIR:-target}/shop-saves/<sha256>`. A different build gets a new
slot if any byte changes. Grants are per launch. Cross-version migration,
per-user profiles and origin separation are future work. This demo uses
synchronous disk I/O for the tiny slot.

## Which runner powers belong on the platform?

Start from the [Lua runner API](../crates/kui-cli/src/lua/runner_meta.lua)
and the native UI. A manifest sets a ceiling. Viewer policy, available
services and the user's choice can each narrow it. The viewer owns device
permissions. A server file chooser needs a separate server authorization
and remote listing. A device file chooser returns a viewer-side handle.
Uploading those bytes is another action with a named destination.

| Area | Proposed scope and decision | Implemented for guests |
| --- | --- | --- |
| Layout, drawing, accessibility, animation | A clipped surface, its own actions, local clock and frame requests | Subset |
| Input | `input.pointer` inside the surface. Focused keys, IME and gamepads are separate | Pointer position and clicks |
| Assets | Bundled PNGs up to 2 MiB each are baseline. External reads require a separate grant. Fonts and sound need separate resource limits | PNGs |
| Private state | `storage.private` with a quota. Future SQLite and temporary storage share the app budget | One optional slot |
| Local computation | Math, string operations, formats, codecs, hashes and random bytes within CPU and memory limits | Lua subset |
| Timers and workers | Count, lifetime and CPU budget per instance. No ambient worker privileges | Frame requests only |
| Clipboard, file pickers, drops | Gesture-bound paste, copy or selected handles. Separate read, overwrite and export | No |
| Window and OS integration | Fullscreen, external links and notifications mediated by the viewer | No |
| HTTP and app messages | Named origins, operations, byte limits and explicit export. Recheck redirects. Isolate credentials | No |
| Media | User-initiated playback. Separate mic, camera and screen grants with visible stop controls | No |
| Secrets and identity | Broker a named operation for one service. Keep secret values in the broker | No |
| Logging, diagnostics, trace | Rate-limited local logs. Separate review for export or recording | No guest log API |
| Process, environment, raw filesystem, listeners, input injection, native plugins and arbitrary shaders | Keep in the trusted runner. No generic grant-all switch | No |

The table proposes a platform, including features beyond the existing runner.
Like [Deno's permission model](https://docs.deno.com/runtime/fundamentals/security/),
make access explicit. Prefer a concrete object such as one chosen file over
a long list of system permissions. Recheck revocation at use and cancel work
on teardown. Local-only saves plus network access can become an upload path.
A grant review should show the combination and destination.

## Where Wasm fits

Keep one surface extension contract. A pack could offer a Wasm implementation
of the same interface as Lua. The viewer selects a compatible runtime before
approval. An alternative implementation must stay within the permissions
shown. No runtime-specific document nodes or exposed Rust structs are needed.

The next ABI test would use a versioned [WIT interface](https://component-model.bytecodealliance.org/design/wit.html)
for lifecycle, bounded input batches, a frame result and opaque resource
handles. Submit drawing commands in batches. Keep assets in viewer memory.
Compare the same flight's cold start, binary size, peak memory and frame
gaps against Lua before putting a Wasm engine in every viewer. No Wasm
runtime or cross-language binary ABI is implemented here.

**This is not a sandbox.** In the original inline mode, Lua shares a process and UI thread with the
viewer, can return UI trees and has no hard execution or allocation limit.
The consent UI sits inside the page. For untrusted packs we need trusted
viewer chrome outside page control, verified publisher and origin binding,
an isolated interruptible worker, bounded decoding, validated drawing and
events, and brokered handles. A signature identifies a publisher.
[Wasm isolation](https://webassembly.org/docs/security/) still leaves
the host responsible for imports. Start with no ambient WASI access.

## What happens to the connection?

The optional [loopback bridge](../scripts/shop-path.py) uses
[aioquic](https://aioquic.readthedocs.io/en/latest/asyncio.html) for one
reliable stream. After a 1.2 second handshake timeout it tries TCP with
[TLS 1.3](https://docs.python.org/3/library/ssl.html). Both paths verify
the same temporary server identity. TCP fallback follows the precedent of
[HTTP/3 deployment guidance](https://www.rfc-editor.org/rfc/rfc9114.html#section-3.1).
A proxy that only accepts HTTPS may still reject custom ALPN. A real
deployment should test an HTTP-compatible option such as WSS on 443.

* Ctrl+8 drops UDP datagrams in the adapters. The existing delay and
  bandwidth simulator schedules document records around the bridge.
  It does not shape handshakes or reproduce real Internet congestion.
* Only this mode requests a leased attachment. One probe per second
  runs independently of UI acknowledgements. Missing echoes mark the
  page waiting after two seconds and force a fresh attach after six,
  each plus a simulated round-trip margin. The host releases its single
  seat after eight seconds without a probe. Fresh connections never replay
  buffered transport bytes. Durable [operation receipts](remote-checkout.md)
  remain an application concern.
* Restoring UDP forces a reconnect in this demo. In production keep a
  working fallback, race connection setup before application attach,
  cache failures briefly and use an authenticated session across paths.
  No early writes or automatic duplication of in-flight operations.
* Only the middle hop is encrypted. Both ends are local TCP, the adapters
  share a Python process and the viewer has no user authentication here.
  Default direct mode is still plain loopback TCP. Neither mode is ready
  for a public server.

## Release observations

At 350 ± 35 ms each way and 256 kbps, silently dropping UDP took roughly
ten seconds to reach a fresh shop on TCP + TLS. In a raised window the
game advanced from view 416 at 7.19 s to view 1372 at 15.24 s across the
waiting, disconnected and recovered samples. The largest logged requested
frame gap in that interval was 17.0 ms. These measure view updates on one
machine, not display latency. An earlier background run had gaps over a
second. The native runner throttles covered windows. A shop restart with
UDP blocked preserved a paused game. Restoring UDP brought QUIC back.

A scratch headless check verified decline before guest evaluation, a saved
value surviving an oversized write, revocation of retained functions,
no save API on the next unapproved launch and steering across three sizes.
Packs with the wrong ID, a newer major or an unknown required permission
failed before launch. An unknown optional permission was ignored.
