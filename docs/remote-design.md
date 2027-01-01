# Where should a Kui app run?

See [Kui networking](kui-networking.md) for the later proposal connecting these placements to user-composed data and durable operations.

[Folio in isolated workers](remote-semantic-workers.md) exercises both placements, native editing, revocable sync over TLS, and matched Lua and Rust Wasm measurements. The [earlier Folio report](remote-folio.md) records the in-process baseline.

**Draft for review.** Choose who owns each part of the UI, then separately choose which services it can talk to. A remote screen needs no executable from the host. A local program needs no Kui connection. An embedded program can outlive a connection that delivered its surrounding screen.

| Placement | Who decides what the user sees? | What survives loss of the shop? |
| --- | --- | --- |
| Remote document | The host sends a tree, data, operations and resource offers. Installed components handle layout and interaction. | Loaded data, scrolling, editing, selection, drafts and explicitly supported pending changes. Authoritative prices and order outcomes require the host. |
| Local surface inside a document | The document allocates a rectangle. A viewer-owned worker handles its input, state and drawing. | The flight continues. The viewer can resize it, pause it or stop it. Replacing a connection must not restart it. |
| Local root surface | The viewer opens a pack directly. The worker owns the application. | The same flight runs without a shop, a session, or a document transport. |

This is a useful part of the client/server component analogy. There is no automatic transfer of closures, hydration of arbitrary server code or requirement to keep a matching server runtime. Decide where the state lives once. For example, the shop owns the price, the viewer owns the current quantity field, and the game owns ship position. A local basket echo is provisional. A receipt is authoritative.

## Three contracts with different lifetimes

1. **Document protocol.** Negotiate supported operations, components and resource versions. Address view state by stable keys and keep focus, selection, scroll, IME and resize local. Keep expressions bounded to named fields, selection, templates and a small set of edits. A need for a simulation loop is a good reason to use a surface. Repeatedly adding special operations for individual apps defeats the purpose of the document.
2. **Local surface ABI.** A viewer provides a viewport, clock and scoped input. A worker returns bounded drawing data. The same viewer can host a surface in a page or at the root. Internal IPC, guest runtime and document versions can evolve independently. Page-to-guest messages, if needed, should be explicit typed ports with size limits and revocation. Never expose the parent session implicitly.
3. **Optional application service.** A pack can have zero services. A future pack could implement its own framing, synchronization and retry rules over a viewer-provided connection to an approved endpoint. A pack that wants document subscriptions could ask for those specifically. An unrelated multiplayer or sync service should have no dependency on DOC1. Folio now tests this with bounded records to one local service.

For the third contract, start with a named outbound service and a bounded asynchronous stream. Show the user who published the pack, what endpoint it wants and why. The viewer authenticates the endpoint and issues an opaque handle. The app owns the bytes above that channel. Closing the grant closes the channel. Datagram access, listening, device files and delegated credentials would each need independent decisions. The page cannot grant its own privileges to a guest. A local picker selects a device object, a host picker selects a server object, and transferring between them needs a separate action.

Keep distribution independent too. A local pack, a verified download and an enterprise install could target the same ABI. Namespace identity by publisher and package, pin content by digest, and negotiate runtime and ABI requirements independently of the viewer build number. Ask again when permissions expand. Pack-owned resources are intrinsic. A signature identifies a publisher, while permission to run or access external data belongs to the user. Missing optional resources get local fallbacks. A missing required capability or incompatible guest leaves a usable page with an unavailable surface. The current shop uses signed data resources and **locally supplied executable packs only**.

## Failure rules worth keeping

- Mark stale data where it appears. Keep drafts and local interactions usable. Distinguish queued, submitted with outcome unknown, rejected and confirmed. Coalesce superseded state such as pointer movement. Never coalesce a checkout.
- Separate a subscription cursor from the identity of a write. Commit business changes and a receipt together. Reconnect with the same operation identity, reconcile before retrying, and expose an unknown outcome when evidence expires. The [checkout experiment](remote-checkout.md) covers a single local ledger. External payments need their own reconciliation.
- Bind surface lifetime to a viewer-owned instance. Preserve it across a document reattach with the same authorized identity. Define explicit replacement, removal, revocation and Stop behavior. Reject late replies from previous instances. A guest failure should leave a working parent.
- Reserve space for interactive records. Route content-addressed asset transfers separately, bound queues and cancel obsolete work. Preserve ordering within each stream. A document must render with a placeholder even when it arrives ahead of its assets. The [collection experiments](remote-collections.md) and [resource experiments](remote-assets.md) explain why identity matters across these boundaries.

## Did we recover the extra frame?

The previous worker sampled input while drawing, after polling the worker. Send changed input from the native after-input hook instead. Poll without waiting, stage an already completed delta in order, and wake the viewer on an early reply. Apply it at paint if ready. Otherwise draw the last completed layer and schedule another frame. There is at most one in-flight request. The viewer never waits for a worker tick in this path.

Release Lua Solar Shift, headless frame driver. The nominal 2 ms gap between input and drawing measured about 2.5 ms at the median. Times are median input to completed CPU frame in milliseconds. The final column counts samples reflected in the immediately following paint.

| Rate | Inline | Polled worker | Early worker | Early, same paint |
| --- | ---: | ---: | ---: | ---: |
| 120 Hz | 2.87 | 11.34 | 2.90 | 347 / 360 |
| 60 Hz | 2.96 | 19.76 | 3.00 | 171 / 180 |

Polled achieved zero same-paint replies. With **no scheduled gap**, early achieved just 59/360 at 120 Hz and 31/180 at 60 Hz. Medians rose to 8.47 and 16.52 ms. A late event can still miss the deadline. Do not add a fixed wait to manufacture a better hit rate. Superseded samples count against the hit rate but have no output latency. The driver paces frames, skips warmup and tracks request sequences. It measures neither OS event delivery nor GPU presentation. Real input phase and the native wake path still need display traces.

## Does QUIC protect the basket?

The [probe](../scripts/bench-shop-lanes.py) uses the release Port Roast host, its real basket action and its 11,740-byte font. Each trial attaches afresh, starts a fetch, then changes quantity 12 ms later. It checks the acknowledged total and the full font digest. The [bridge](../scripts/shop-link/main.go) routes Fetch and KAR1 separately from interactive records. The controlled middle hop uses QUIC streams or TLS over TCP through the same in-memory IP simulator. The two short loopback legs still speak plain DOC1.

Each cell is a median in milliseconds from the basket action, 12 trials per configuration per loss condition, 96 attachments total. There is 20 ms of delay each way. The loss case drops one large downstream IP packet during the first 4 KiB font chunk. It does not drop an application message or inject a sleep to emulate recovery.

| Transport | Basket, clean | Basket, loss | Whole font, loss | Basket before lost chunk, loss |
| --- | ---: | ---: | ---: | ---: |
| One QUIC stream | 45.25 | 71.32 | 159.96 | 0 / 12 |
| Two streams on one QUIC connection | 46.52 | 45.81 | 159.65 | 12 / 12 |
| One TLS/TCP connection | 46.71 | 70.34 | 199.54 | 0 / 12 |
| Two TLS/TCP connections | 46.48 | 45.17 | 202.42 | 12 / 12 |

**Keep traffic separation in both transports.** It saved about 25 ms under this fault. QUIC finished the font sooner here. The basket results give no reason to require UDP. The test excludes startup, bandwidth contention, mobile handoff and sustained or burst loss. Two TCP connections also have independent congestion control. Test fairness, handshake cost and cancellation under a shared bottleneck before choosing defaults. This bridge evaluates the scheduling idea. It is not a deployed transport or an authenticated Internet service.

## Can one program run embedded and alone?

Yes for the [procedural Solar Shift edition](../examples/wasm/solar-shift/guest.rs). One 4,744-byte compressed pack contains a manifest and a Rust-compiled Wasm module. No guest Lua travels on the wire. The local viewer still uses Lua internally. The optional interpreter increased the macOS arm64 release CLI from 39,675,536 to 41,619,696 bytes. The original Lua game has a different drawing workload and supports saves. Comparing these two as a runtime speed test would be misleading.

The [worker](../crates/kui-cli/src/remote/document/wasm.rs) requires ABI 1.0, a linear memory and four exports, `surface_abi`, `inbox`, `outbox` and `tick`. It passes the same tick and drawing packet format used for the Lua worker. This experiment provides no imports, limits linear memory to 4 MiB and gives each tick two million interpreter fuel units. The demo can interrupt a spinning guest. These limits do not constitute a production sandbox.

In a release run with the same nominal lead, the Wasm worker returned in time for 321/360 paints at 120 Hz and 173/180 at 60 Hz. Median input to CPU output was 2.97 and 2.99 ms. In the interactive shop, blocking UDP changed QUIC to TCP + TLS and restoring it switched back. One worker stayed alive across both reattachments and a resize. The standalone launch has no DOC1 client at all.

## Reproduce the prototypes

From the repository root, use the Go toolchain specified by [shop-link](../scripts/shop-link/go.mod) and the Rust `wasm32-unknown-unknown` target for the Wasm build.

```sh
python3 scripts/compare-remote.py --shop --split --drop-font --wasm --stats
```

Choose Play Solar Shift, Start game, then click the flight area. Ctrl+4 cuts the connection, Ctrl+7 restarts the shop, and Ctrl+8 toggles simulated UDP loss. The interactive shop adds the normal viewer profile to the private IP link. Replace `--split` with `--single-stream` for shared delivery, add `--tcp` to force TCP, or use `--polled` to compare input scheduling. Omit `--wasm` for the original Lua game. The loss switch forces a fresh resource cache.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
python3 scripts/pack-flight.py
target/release/kui surface target/wasm-demo/solar-shift-wasm.kui
```

The last command opens the same program directly. For the controlled probe and frame driver, close busy demos first. No system network settings are changed.

```sh
python3 scripts/bench-shop-lanes.py 12
target/release/kui pack examples/lua/apps/solar-shift --format kui --out target/worker-demo
target/release/kui __surface-bench target/worker-demo/solar-shift-0.1.0.kui
KUI_BENCH_LEAD_MS=0 target/release/kui __surface-bench target/worker-demo/solar-shift-0.1.0.kui
target/release/kui __surface-bench target/wasm-demo/solar-shift-wasm.kui
```

## What still needs a decision?

The prototypes are enough to draft the architecture. Before freezing a public interface, prioritize these tests.

1. **Prove the boundary with a regular app.** Run a local editor with native text, accessibility, keyboard focus, IME, clipboard and a picker. Embed it and open it alone. A game proves a drawing surface. A usable app SDK needs a semantic UI path too. Try reusing document components locally.
2. **Prove independent networking.** Give that editor one revocable service handle with a small app-defined sync protocol. Deny, grant, reconnect and revoke it during a write. A dropped shop should leave the editor and its unrelated connection intact. A denied grant should leave the draft intact. Decide how sign-in and delegation work.
3. **Define the trust boundary before accepting downloaded executables.** Specify publisher identity, update and rollback policy, revocation, per-user storage, hostile inputs, OS isolation, resource budgets and viewer-owned permission UI. Cover both the worker and the viewer's drawing decoder.
4. **Write conformance cases.** Specify which keys survive a reattach, when a session expires, who can resume, how old operations and duplicate receipts are handled, and how mixed ABI and document versions fail. Include a missing extension, a second writer, a process crash and an expired receipt.
5. **Measure the actual deployment.** Repeat on a shared constrained link with burst loss, competing assets, blocked UDP from startup and a network change. Measure time to usable screen, tail latency, queue growth, power, and input to visible presentation on multiple machines. Decide if maintaining two transports pays for itself.

Keep local interaction, explicit authority and independent lifetimes as the design commitments. Treat DOC1 encodings, transport preferences, the prototype guest ABI and the interpreter choice as replaceable.
