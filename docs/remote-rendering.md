# Remote rendering with Kui

See [Remote Kui with local interaction and two-sided I/O](remote-interfaces.md) for the follow-up design based on the native viewer and Preferences experiments.

**Try the native prototype.** The [runner guide](../crates/kui-cli/README.md#native-remote-window) walks through `kui serve`, `kui connect` and the link simulator. The implementation uses loopback TCP, one retained app and a fresh drawing stream on every connection.

The research below describes the original proposal against [57a82bd3](https://github.com/qxuken/kui/tree/57a82bd379436a19bcd4d83fe5f884afbefcc317). Its measurements cover the local encoding experiment and predate the native viewer. The browser, WebSocket transport and wider protocol below remain proposals.

**Build a remote window backend.** Run one app, one headless window and one authoritative Core on the server. Give an installed native viewer and a browser viewer the same versioned drawing protocol. They paint locally and own immediate platform interactions. A connection attaches to a running app. Keep the app alive briefly after disconnect so the viewer can attach again and rebuild its drawing cache.

This is server-side view construction, layout, shaping and glyph rasterization with client-side compositing. It suits a hosted tool where the server has the app, fonts and data. It produces a canvas in the browser. It does not produce indexable HTML or make an arbitrary app usable offline.

**First milestone.** Connect a native viewer to one trusted Lua/Kit app over binary WebSocket. Reuse the headless test driver and the packed browser renderer's record format as starting points. Disconnect halfway through a slider drag, reconnect to the same app, and prove the drag did not commit. Then open the same app in a browser viewer.

The [encoding experiment](#a-local-check-on-todays-core) suggests that small updates can fit poor links. The bigger risks are [restoring the right state](#disconnects-and-recovery) and [handling input locally](#what-must-feel-local). The [prototype plan](#the-experiment-to-build-first) tests all three.

## Where to split

| Boundary | What crosses | When to choose it |
| --- | --- | --- |
| After GPU rendering | Changed pixel tiles or video, plus input and semantics | The viewer may see only final pixels, the app requires unsupported graphics, or most pixels change every frame. Budget server rendering and encoding separately. [RFB](https://www.rfc-editor.org/rfc/rfc6143.html) is a tile protocol reference. |
| **After Core, before GPU** | Ordered drawing, resource revisions, interaction and accessibility data going out. Platform input coming back | Best first experiment for existing runner apps. One implementation of the view, text metrics, hit testing and event routing. [NetImgui](https://github.com/sammyfreg/NetImgui) demonstrates a similar immediate-mode split. |
| Before layout | Stable keyed components, properties and allowed events. Local Core runs the widgets | Best for server-defined forms and workflows needing immediate edits, reflow and local animation. Requires an explicit component vocabulary and ownership of drafts. See [Remote Flutter Widgets](https://pub.dev/documentation/rfw/latest/rfw/). |
| Below the app | Domain data, revisions and operations | Best for a native editor, offline work or data that must remain local. Keep the ordinary [native App](../crates/kui-native/src/app.rs) or packaged browser app. Wake it when data arrives. |

A transparent tree protocol would have to answer synchronous questions during a view, including text measurement, hover and scroll geometry. [Component replay](../crates/kui-core/src/runtime/replay.rs) already tracks those reads and excludes some frame effects and cells. The [Node frame codec](../crates/kui-node/src/binary.rs) serves a matched binding pair. Neither is a portable client runtime. If the first use case is a form builder, prototype keyed local components against the same interaction tests before committing to remote drawing.

## What survived the original experiment

The prototype is on `origin/claude/over-wire-rendering-experiment-249ea0`. Read it locally with `git show 1149ea7b:examples/rust/tools/wire.rs`. The [demo](https://github.com/qxuken/kui/blob/1149ea7bfac1d60745b123c74f1af9d499a69d74/examples/rust/tools/wire.rs#L1-L45) ran a headless Core against winit and wgpu, delayed TCP in both directions, and predicted wheel motion using extra painted content. Its [encoder](https://github.com/qxuken/kui/blob/1149ea7bfac1d60745b123c74f1af9d499a69d74/examples/rust/tools/wire.rs#L335-L641) used literals, copies and translated runs, atlas differences, texture revisions and compression. Its [accept loop](https://github.com/qxuken/kui/blob/1149ea7bfac1d60745b123c74f1af9d499a69d74/examples/rust/tools/wire.rs#L691-L795) even kept the app and Core across sequential connections. Each socket got fresh encoder state.

Keep the run encoding and scripted gestures. Replace same-build memory layouts, synchronous writes on the frame thread, unbounded input, and reuse of one demo app for whoever connects next. The old checksum detects a bad quad reconstruction. It can't establish that the clips, atlas or textures match. The branch's `Core::set_overscan` is absent here.

### A local check on today's Core

A 24-row synthetic job list produced 1,296 quads, one clip and a 256 × 256 RGBA atlas. The table gives **compressed bytes**. The atlas column is the full page compressed separately, zero when unchanged. It is a sizing reference only.

| Frame | First row / scale | Full quads | Run stream from previous frame | Atlas if replaced |
| --- | --- | ---: | ---: | ---: |
| A | 0 / 1× | 7,280 | 7,288 | 9,761 |
| B | 1 / 1× | 7,319 | 176 | 0 |
| C | 10 / 1× | 7,301 | 837 | 0 |
| D | 10 / 1×, unchanged | 7,301 | 18 | 0 |
| E | 10 / 2× | 8,359 | 8,367 | 20,316 |
| F | 10 / 1× | 7,360 | 7,367 | 9,718 |

An independent decoder reconstructed all six quad arrays byte-for-byte. Deliberately applying B→C to A, bypassing the original checksum, gave **375 wrong quads** despite the right array length. Encoding A→C directly took **904 bytes** and decoded exactly. That is the operation to perform when B was never sent. If B is already in an ordered stream, it must still be applied, even when the viewer skips painting it.

At a gross 256 kbit/s, B's quad delta takes at least 5.5 ms to transmit. E's full quads and atlas take at least 896 ms. Both figures exclude headers, input, clips, semantics, congestion, round trips and rendering. The row window changed by index, without a gesture or actual network. This measures encoding potential on text, not frame rate or end-to-end latency.

<details>
<summary>Reproduction recipe</summary>

Build `cargo build --locked -p kui-core --no-default-features`. Use one `Core::new()`, load [Noto Sans Mono](../crates/kui-cli/assets/fonts/NotoSansMono-Regular.ttf) with `add_font_data`, then call this for each pair in the table.

```rust
let mut ui = core.frame(Size::new(800., 600.), scale);
ui.configure_root(NodeSpec::column().fill());
for i in start..start + 24 {
    ui.text(&format!(
        "Row {i:04}  job-{:08}  region-{:02}  duration {:04} ms  bytes {:07}",
        i * 7919 % 100000000, i % 15, i * 223 % 10000, i * 67003 % 10000000
    ), TextStyle::new(16.).font(font));
}
ui.finish();
```

Read `core.output()`, copy quads and atlas pixels, then `mark_uploaded()` on the atlas. For this local comparison only, use the old file's `W`, `QUAD`, `quad_bytes` and `encode_quads(..., true)` (lines 199–225, 258, 261–268, 400–515) with current `kui_core::display::Quad`. A starts from an empty array. Each full array is 124,416 bytes on little-endian arm64 here. Use Python `zlib.compress(data, 3)` separately on each buffer (zlib 1.2.12). Decode the little-endian count, then opcode 0 with count and literal records, or 1/2 with base index and count. Opcode 2 adds two f32 offsets to each copied record's first two f32s. Compare all 96 bytes per record. Repeat with A as the base for C.

</details>

## Server integration

```text
native viewer or browser
    input, applied revision, viewport  ─────►  authenticated gateway
    drawing, semantics, replies        ◄─────  socket writer + pacing
                                                    │ bounded IPC
                                      one worker per live app session
                                      ├─ session owner, Lua/Kit or Rust App
                                      ├─ HeadlessRunner, Core, effect policy
                                      └─ owned latest drawing → encoder
```

1. **Launch.** For a proposed `kui serve APP`, reuse [CLI startup](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-cli/src/main.rs#L547-L669), [host::Runner](../crates/kui-cli/src/host.rs) and the existing project launcher. Create fresh run state, load Kit and the app, disable watch, shots and devtools, install extensions, pin fonts and system preferences, then call `open_headless`. A Rust app can enter through that launcher directly. [kui-runner](../crates/kui-runner/src/lib.rs) supplies shared packaged Lua facilities. The full desktop host still lives in the CLI. Start there and extract only the common host code a second binary needs.
2. **Drive.** Follow the [test session](../crates/kui-cli/src/testing/session.rs). In production use [turn_until](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-native/src/headless.rs#L338-L445) with real wakes and deadlines. Its bool means alive. Compare `frames()` before and after. On an advance, snapshot [Core::drawn()](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/runtime.rs#L2413-L2436) plus background, cursor, semantic and input metadata. The [headless frame](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-native/src/headless.rs#L662-L727) already calls `output()`. Publish once per built frame, outside `view`, which [can be skipped or repeated](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-native/src/gui.rs#L4439-L4466). Use `turn_at` and controlled app clocks for deterministic tests.
3. **Isolate work.** Keep the [Rc-backed Session](../crates/kui-core/src/session.rs), Core and VM on one owner thread. Validate and bound incoming events before the [headless inbox](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-native/src/headless.rs#L61-L108). Let the owner submit a known batch and record its sequence at the turn boundary. Avoid racing a separate network watermark against the inbox. Use a wakeable mailbox integrated with the runner's wait for this. Copy owned records, retain immutable image buffers and copy changed atlas data before another turn. Give compression and socket writes separate budgets. A slow viewer may waste a frame, never block the next input or another app.
4. **Separate effects.** [apply_asks](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-native/src/headless.rs#L732-L761) consumes clipboard requests, cancels dialogs and discards audio and most window commands. Add a host policy hook there before consumption. Classify each request as local to the server, an allowed viewer request with ID, scoped reply and timeout, or unavailable. Begin with a private clipboard and cancellation for unsupported services. Keep announcements and one-shot effects independent of replaceable drawing. Preserve [run cleanup](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-cli/src/main.rs#L547-L561) on every exit, including failed startup and expired sessions.

### Two kinds of I/O isolation

**Responsiveness.** Use one owner for app state, bounded work per turn and asynchronous services. Socket reading, encoding, storage and network calls must never make a turn wait for a peer. A trusted app can still block itself in a synchronous callback. Route slow operations through a service queue modelled on [Ops](../crates/kui-cli/src/ops.rs). Deliver typed completions to the owner and wake it. Separate durable server jobs from transient viewer requests. Cancel the latter on detach and discard replies from an old connection.

**Authority.** Start on loopback with an operator-selected, trusted app and a launch credential. [ADR 0064](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/docs/adr/0064-the-kui-runner.md#L104) explicitly grants desktop scripts full trust. The [CLI modules](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-cli/src/modules/mod.rs#L462-L476), [process environment](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-cli/src/project.rs#L396-L426) and [Lua asset loading](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-lua/src/lib.rs#L2464-L2645) rule out treating headless mode or a filesystem wrapper as a sandbox.

For multiple users, authenticate at the gateway, check browser origins, authorize each attachment and operation, and bind resume credentials to principal, app and session. Use TLS and rotate short-lived resume credentials. Never accept code selection, raw app messages, server paths or shell commands from the viewer. See [WebSocket security considerations](https://www.rfc-editor.org/rfc/rfc6455.html#section-10) and [OWASP guidance](https://cheatsheetseries.owasp.org/cheatsheets/WebSocket_Security_Cheat_Sheet.html).

Use an independently supervised worker per session initially. Restrict its environment, file access and network, with read-only app files, private storage per principal and temporary per-run cache. [Web mounts](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-web-lua/web/filesystem.js#L185-L248) illustrate the shape. Limit CPU, memory, output, outstanding work, idle time and concurrent workers. A process alone provides no permission boundary. Hosting user-supplied code is a separate project requiring confinement from manifest evaluation through shutdown, including all native imports. The [playground's Lua limits](../crates/kui-web-lua/src/playground.rs) cover only part of that work.

## A protocol for a remote window

Start with binary messages over one ordered WSS connection. Use a transport-independent Rust codec shared by the native and Wasm viewers. A small length-delimited envelope carries a version, mandatory or optional tag, connection generation and bounded payload. Use explicit integer tags and little-endian scalar fields. Encode opaque 64-bit IDs losslessly across JavaScript. Reject incompatible major versions, unsupported required features and malformed lengths before allocation. Negotiate compression per independent record.

| Direction | Proposed message | Contract |
| --- | --- | --- |
| Viewer → host | `Hello(versions, capabilities, limits, viewport, resume?)` | Logical size, physical drawable size, scale, input, renderer, platform preferences and optional prior applied state. Authenticate separately. |
| Host → viewer | `Welcome(session, generation, viewEpoch, mode, limits)` | Exactly one controller. Replace the older generation atomically. Mode is new app, retained app with reset drawing, or later exact resume. |
| Viewer → host | `Input(seq, seenFrame, viewportRev, target, targetRev, event)` | Ordered within a generation. Name the frame actually presented. Include coordinates at button edges and a gesture ID where needed. Resize has its own revision. |
| Host → viewer | `InputResult(through, exceptions)` | Contiguous input processed or rejected, independent of whether a new frame was produced. No claim about a durable write. |
| Host → viewer | `Resource(id, rev, part, total, data)` | Immutable version, bounded chunks, dependency checked before use. Scope to the current view epoch. |
| Host → viewer | `Snapshot(frame, viewportRev, throughInput, scene)` or `Patch(base, frame, …)` | A complete drawing state or exact transformation of one base. Name the resource versions, interaction state and accessibility revision it needs. |
| Viewer → host | `Applied(frame, credit)`, `Resync(reason)` | Highest contiguous installed state and available byte budget, or an explicit request to discard the chain and start a new view epoch. |
| Both | `Effect(id, kind, args)`, `Result(id, status)`, heartbeat, visibility, close | Reliable control independent of the replaceable scene. A user operation that needs durable status gets a separate app-level operation ID. |

### What goes into a scene

Extract the common owned records from [packed_gpu.rs](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-web/src/packed_gpu.rs#L7-L148) and the [test drawing reader](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-cli/src/testing/drawing.rs#L324-L515). The packed web sender already transfers full lists with changed assets between Wasm instances, but [relies on synchronous calls and pointer identities](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-web/src/packed_gpu.rs#L274-L365). Give the viewer locally minted handles. Keep the transport out of Core and GPU backends.

- Preserve [paint order and all side tables](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/display.rs#L52-L205). Include viewport, scale, time, background, quads in physical pixels, complete clips with inner radii and transforms, textures, fragments and sprites. The 13 kinds include group markers with linked indices and segments with endpoint bits. Send complete target tables first. Apply run compression only to exact records. A translated run must reconstruct both f32 positions exactly with every other field unchanged. A visual scroll transform has different rules.
- Start with solid boxes, text masks, clips and selected image modes. [Choose Core output features](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/runtime.rs#L2083-L2117) before emitting. Default to grayscale text. For unsupported effects, use an agreed fallback or reject the scene visibly. Explicit sprite buffers can still appear with compact batches disabled. Allow only known local shader programs by ID in the first network client.
- Track atlas identity per window, page epoch, size, revision and known coverage. [Dirty rectangles](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/atlas.rs#L616-L635) track local uploads. They say nothing about the remote cache. A new epoch invalidates the page even at the same size. Start with a zeroed mirror. Copy the sampled spans for visible glyphs, images and atlas-backed fragment or sprite draws, including the sampling footprint, at the same coordinates. Track changes against the chosen base. A 4096² RGBA page costs 64 MiB uncompressed.
- [Image eviction leaves pixels behind](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/atlas.rs#L885-L896). Avoid sending a raw atlas to a new viewer. Clipped draws, texture sheets, text and accessibility data may still reveal hidden content. Only send drawing data the principal may inspect in full. For screen-only authorization use final composited pixels and explicitly approved semantics.
- Bind every texture by ID **and revision**. Maintain the live resource set even when [one-frame drop notices](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/display.rs#L580-L625) occur on a skipped frame. Retire versions after no active, staged or in-flight scene references them. Pin the current base within the negotiated budget. On eviction of a required asset request it or reset. Never silently substitute stale content.

Build and validate a staging scene, then publish drawing, input metadata and semantics together. Check finite geometry, counts, arithmetic, decoded bytes, dimensions, indices, balanced groups, exact patch output length and resource coverage. Include a consistency digest over canonical state and resource identities. Keep the last valid picture on failure. Avoid partial in-place updates to its GPU textures. An applied scene can be retained for deltas before it is presented. Input always identifies what was presented.

### Backpressure and poor networks

The [browser WebSocket API](https://developer.mozilla.org/en-US/docs/Web/API/WebSocket) has no receive backpressure. [WebSocket fragmentation](https://www.rfc-editor.org/rfc/rfc6455.html#section-5.4) cannot let an ordinary later data message jump ahead of a large one. Give control a reserved budget, limit individual writes and use separate authenticated HTTPS fetches for large immutable assets when needed. Split snapshots into bounded records and return chunk credit during staging, independently of the final scene ACK. Otherwise a snapshot larger than the credit window deadlocks.

Keep one newest **unsent** scene. At send time diff it against the last irrevocably enqueued target in the reliable chain, or the applied base when the chain is empty. Keep a bounded ledger of outstanding revisions and dependencies. Replace unsent work and discard stale encoder results. Never remove an intermediate transmitted dependency. A blocked sender reduces scene cadence, then pauses production of network snapshots. The app continues handling input, timers and required work. If limits or age are exceeded, detach the stalled viewer. Bound ingress too. Coalesce replaceable pointer positions before assigning sequence numbers, preserve button and key edges, composition, gesture boundaries and relative deltas. On overload cancel and resync rather than lose a release.

At 200 ms RTT, waiting for a scene ACK before sending the next caps updates at 5/s. At 256 kbit/s down, 20 updates/s allows 1,600 bytes each gross. A reasonable experiment is four small updates in flight, roughly 6,400 bytes, plus a separately capped staging budget. Just 16 KiB queued ahead costs 512 ms. Pace to measured goodput, cap unsent age and adjust the window. Record bytes and time in every queue. [Blazor's render queue](https://github.com/dotnet/aspnetcore/blob/main/src/Components/Web.JS/src/Platform/Circuits/RenderQueue.ts) is a useful applied-ACK precedent.

Test [WebTransport](https://www.w3.org/TR/webtransport/) only if measured stalls justify another transport. Separate reliable input/control, ordered scene patches and independent asset streams. [QUIC](https://www.rfc-editor.org/rfc/rfc9000.html#section-13) can isolate losses between streams. Declare cross-stream dependencies explicitly. Use [unreliable datagrams](https://www.rfc-editor.org/rfc/rfc9221.html#section-5) only for disposable sequenced absolute previews with a reliable final value. Keep WSS for [networks where UDP fails](https://www.rfc-editor.org/rfc/rfc9114.html#section-3.1).

### Disconnects and recovery

Treat the **app session**, **connection generation** and **view epoch** as separate lifetimes. Losing a GPU resets only the view. A network break fences the connection. Losing the worker ends the live app session.

1. **Attach and synchronize.** Negotiate the viewport and capabilities. Stage a snapshot with every referenced resource and the current semantic tree. Accept targeted input only after presentation. On resize, fence old coordinates until the matching layout is shown. [Headless input drains before layout](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-native/src/headless.rs#L536-L602), so a resize and click in one turn can hit the old layout.
2. **Live.** Re-ACK duplicates. Apply a patch only to exactly its declared base in the current epoch. On a missing base, bad digest, unknown resource or device loss, stop applying patches, retain the last valid image if available and ask once for a new epoch and snapshot. Bound retries. Ignore stale chunks and late replies.
3. **Interrupted.** On socket close or heartbeat expiry freeze mutating input, mark the view disconnected and clear speculative transforms. Cancel held keys, buttons, captures, scroll latches and preedit at both ends. Keep eligible local drafts separately. Never queue raw offline clicks, releases, paste or submits.
4. **Detached.** Keep a bounded number of workers alive under a memory cap and short grace period, initially try 60 seconds. Stop encoding. Continue application timers and already accepted server work under quota. Define pause behavior explicitly for animation-heavy apps. Expire through normal shutdown. Route an authenticated reattachment to the owner of the live session.
5. **Reconnect** with [jittered backoff](https://www.rfc-editor.org/rfc/rfc6455.html#section-7.2.3). Fence the prior connection before allowing input on the new one. In v1 always rebuild the viewer from a fresh snapshot of the retained app. Later permit direct catch-up only from a retained, matching applied frame, resource manifest, viewport and capability set. If the worker died or expired, return an explicit new-session result. Restore only application-persisted state. [Drawing playback](../GLOSSARY.md#testing) cannot restore a VM.

**A dropped drag needs a real cancellation path.** [Headless focus](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-native/src/headless.rs#L558-L571) changes a flag. [Core::set_focused(false)](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/runtime/dispatch.rs#L1784-L1832) releases held state, but [release_primary](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/input.rs#L3110-L3127) may emit an ordinary drag or slider end. The [drag regression test](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/tests/drag.rs#L418-L461) explicitly expects that end. Add a disconnect-specific cancellation reason and suppress synthetic commits. An app that commits on every move has already changed state. Undo requires application support.

**A lost submit reply is ambiguous.** For example, the server saves order 42 and the connection drops before the viewer receives the result. A scene ACK proves nothing about that write. Query the operation by ID after reconnect. Support automatic retries only for app operations with durable deduplication scoped to principal, operation and request content. Record the result and mutation atomically, reject reuse with different arguments, and use downstream idempotency or reconciliation for external effects. Otherwise show an unknown outcome and refresh. See [AWS on safe retries](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/). Arbitrary runner callbacks cannot get exactly-once behavior from a rendering protocol.

For example, suppose an image update was in flight when the connection broke.

```text
Viewer                                          Host
Applied(frame 40)                       ──────► session S, connection 7, view 2
                                        ◄────── texture 9 revision 3, first chunk
                         link lost              keep S, cancel transient input
Hello(resume S, last applied 40)        ──────► reauthorize, fence connection 7
                                        ◄────── Welcome(S, connection 8, view 3, reset)
                                        ◄────── all resources for current frame 48
                                        ◄────── Snapshot(48, includes texture 9 rev 4)
install 48, discard partial rev 3
Applied(48)                             ──────► release unneeded versions
present 48, enable targeted input
```

## What must feel local

Separate immediate feedback from confirmed application changes. At 200 ms RTT, a new server decision cannot appear in the next 16.7 ms display interval. [Mosh](https://mosh.org/mosh-paper.pdf) illustrates the value of predicting a narrow set of interactions and reconciling them against confirmed state.

- **Pointer and intent.** Keep the system pointer local. Publish clipped interaction hints with each scene for cursor shape, wheel consumption, drag regions and editor focus. Send logical coordinates, modifiers and the presented revision. Validate the current server-side target, handler generation, focus and modal state. A row reused for another record must get a new target generation. If that cannot be proved, reject stale activation and refresh. Avoid rejecting every click just because an unrelated animation advanced. [Core::hit](../crates/kui-core/src/runtime/host_hit.rs) includes painted blockers and is insufficient as an action identifier.
- **Scroll.** First use authoritative scrolling. Then opt in one axis-aligned list with explicit moving draw ranges, fixed clips, stable scroll IDs, bounds, drawn offset and measured painted coverage. Clamp local motion to that coverage. Reapply only deltas beyond the frame's `throughInput`, even when an input receipt arrived earlier. Never mutate the decoded base. Inverse-map the next click against the displayed transform and verify row identity, or gate the click until confirmed. [Firefox APZ](https://source.firefox.dev/docs/gfx/AsyncPanZoom.html) models this. [Virtualized rows can be absent](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/runtime/scrolling.rs#L104-L136). Both the view and emitter need overscan. At 1,500 logical px/s and 200 ms before correction, 300 px covers just the travel, with no jitter margin. Defer nested [gesture chaining](../crates/kui-core/src/runtime/gesture.rs), custom listeners, transformed clips and eased scroll until tested.
- **Editing.** Keep IME composition, caret positioning and provisional selection local. For immediate visible typing, give an opt-in plain field a local editor overlay and suppress its corresponding remote text while active. Exchange field identity, base revision, edit sequence, selection and authoritative value. Preserve newer drafts on delayed echoes, commit composition once, and surface conflicts after resync. [Controlled values can overwrite edits](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-core/src/ui.rs#L1858-L1864). [LiveView](https://phoenix-live-view.hexdocs.pm/syncing-changes.html) is a useful precedent. Complex editors should keep the editor model locally if round-trip latency is unacceptable.

### One codec, two viewers

**Native.** A proposed `kui connect URL` opens a winit window with wgpu, input adaptation and a reconnect overlay. It requires no app VM or second layout pass. Expose the currently Wasm-gated [atlas upload](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-wgpu/src/lib.rs#L2351-L2374) and [presentation](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-wgpu/src/lib.rs#L2905-L2914) methods for native use. Feed an owned semantic tree and announcements to [kui-access](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-access/src/translate.rs#L110-L139). Route supported accessibility requests back through generation checks. Test Metal and DX11 as later backends.

**Browser.** Reuse the [standalone Wasm renderer](../examples/web/packed_renderer.rs) and [PackedRenderer](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-web/src/packed_gpu.rs#L411-L574). Keep DOM focus and input independent of the GPU canvas. Adapt [canvas.js](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-web/canvas.js#L370-L452) and [editor.js](../crates/kui-web/editor.js) to answer immediate decisions from the presented scene. The current bridge calls into local Wasm synchronously. A server round trip misses the window for [touch behavior](https://www.w3.org/TR/pointerevents3/#determining-supported-direct-manipulation-behavior), focusing an editor during a tap and [clipboard events](https://www.w3.org/TR/clipboard-apis/#clipboard-event-api). Respect [IME event ordering](https://www.w3.org/TR/input-events-2/#input-event-order-during-composition). Convert DOM UTF-16 offsets to Core UTF-8 boundaries using the [access mirror](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-web/src/access.rs#L30-L107). Preserve keyed focus and redact secrets. The mirror exposes only a subset of native semantics.

On [WebGPU device loss](https://www.w3.org/TR/webgpu/#dom-gpudevice-lost), preserve the DOM, rebuild the renderer and resynchronize the view. The [packed browser fallback](../crates/kui-web-lua/web/packed-gpu.js) assumes a local app and the [Canvas 2D painter](../crates/kui-web/src/canvas.rs) omits effects. Require WebGPU for the first browser demo and show an explicit unsupported state. Add pixel fallback only if that audience warrants a server renderer.

## The experiment to build first

Use one operator-owned Lua/Kit job list with a counter, reorderable rows, filter editor, slider, mutable thumbnail and a save operation backed by a test ledger. Give every job a stable business ID. Have a timer reorder rows while the user interacts. Run the same scripted input through local headless, native remote and browser remote. No additional windows, remote file paths, custom shaders or user-uploaded apps in this experiment.

| Stage | Deliverable | Gate before moving on |
| --- | --- | --- |
| 1. Drawing playback | Extract a shared `kui-wire` codec. Drive the CLI headlessly into a memory transport. Full lists and versioned assets first. | Reconstructed scenes and same-backend pixels match local output. Exercise atlas reset, changed texture with the same ID, invalid indices, malformed sizes and missing chunks. Use [drawing tests](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/crates/kui-cli/src/testing/drawing.rs#L727) as references. |
| 2. Native loop | WSS over loopback, native viewer, input validation, snapshot reconnect and session expiry. Then add run compression and bounded pipelining. | Disconnect after down, during drag, after save before reply, and halfway through a resource. No stale activation, synthetic commit, duplicate ledger entry or remaining held key. A second controller fences the first. Test both warm worker and worker restart. |
| 3. Browser loop | Wasm receiver, DOM input bridge, accessibility, resize, background tab and GPU reset. | Verify composition and selection with emoji and RTL text, mobile keyboard, clipboard consent, keyboard-only navigation and screen reader focus. Extend [browser smoke tests](../examples/web/README.md). Check a real mobile device. |
| 4. Responsiveness | Add one predictive list and one local draft field. Compare with a locally rendered keyed list and form using the same server data. | Flick and immediately click a moving row. Always reach the intended record or explicitly reject. No flash of stale text. Measure whether the simpler local-component version wins. |

Run both directions through a reproducible network emulator such as [netem](https://man7.org/linux/man-pages/man8/tc-netem.8.html). Start with loopback, 80 ms RTT at 5 Mbit/s, then 200 ms RTT at 256/64 kbit/s down/up. Add 2% random loss, jitter and a five-second outage in separate runs. Apply half the desired RTT per direction. Also stall the reader, suspend the tab, change scale, evict the cache and exceed the grace period. Replay a long session to check memory plateaus. Verify saturation in one session leaves a second session responsive.

Record p50/p95/p99 on the viewer's monotonic clock for input to first visible local response, input to authoritative presentation and reconnect to first usable frame. Report cold and warm bytes separately, plus queue age, bytes outstanding, resource misses, CPU, peak memory per worker, corrections and rejected inputs. Initial targets are p95 local feedback within two refresh intervals, warm small actions within one RTT plus 75 ms on the lossless profile, and recovery within handshake plus snapshot transfer time plus 250 ms on a retained worker. These are proposed targets. Correctness and bounded memory are hard gates.

**Decision.** Proceed with remote drawing for hosted tools if the client can stay small and the common interactions pass those gates. If staying responsive requires duplicating most editor, layout or widget behavior in the viewer, move those screens to local Core with versioned data or keyed components. Changing the socket transport cannot remove the latency of an application decision.
