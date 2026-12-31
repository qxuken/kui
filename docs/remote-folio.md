# Folio · one editor in two places

**Historical baseline at `prototype/folio`.** The launcher now runs [isolated Lua and Wasm workers](remote-semantic-workers.md). See that report for current commands, storage locations, TLS and measurements on the editor.

In the original trial, `python3 scripts/folio.py` built a release binary and a 2,330-byte local pack, started two independent loopback services, and opened two native windows. Today that command launches [FOLIO/06](remote-client-witness.md). Use `--only standalone` or `--only embedded` to run just one. The first requires no document server. Each launch starts a new service, so use the default paired launch to collaborate.

- **Alice** opens the pack as the root component via `kui surface`.
- **Bob** opens a server document via `kui connect`. Fieldwork owns a header, counter and empty slot. The viewer fills that slot with the same pack. The document host receives no editor text.
- **Folio** owns a separate connection and protocol. Choose **Allow sync** in each window to share the note. It starts with 350 ± 35 ms one way and 256 kbps. The speed button cycles the same simulator profiles as the document viewer. The two services can fail independently.

## Try the failures

1. Wait for both windows to show **In sync**. In Bob's window use **Revoke sync**. Change his last line and Alice's first line. Alice's edit reaches the service. Bob can still use **Ping host** and edit privately.
2. Close both windows and relaunch. The private draft and its common ancestor survive. Permission is off at launch. Allow sync in each window to merge both changes. Regranting means unsent edits can become shared.
3. Use **Cut 12s** on one client, edit the same line differently on both, and wait. The disconnected editor shows the shared version alongside its draft. **Keep mine** proposes a replacement. **Use shared** discards the local edit. **Keep both** concatenates the two complete notes for manual cleanup.
4. On Bob's window, **Ctrl+4** cuts just the document host. Continue typing. The separate editor session still works. The outer page can say **Page offline** while Folio says **In sync**.

I verified both client layouts in release mode. After revocation the sync service observed a disconnect. Alice reached revision 2 while Bob stayed on revision 1. Both drafts reloaded without automatically connecting. Regranting merged the first and last lines into revision 3. After a conflicting edit, choosing **Keep both** reached revision 5 on both clients while Bob's page was offline.

## The boundary

The [local pack](../examples/lua/folio/client/main.lua) uses real Kui `edit`, column, row and text primitives. Native text editing owns selection, navigation and layout. No remote key echo, remote Lua, rendered bitmap or guest canvas is involved. This prototype runs a **trusted Lua component in the viewer process**. The process-isolated drawing worker does not yet have a semantic UI ABI.

The [viewer](../crates/kui-cli/src/remote/document/components.lua) owns the grant controls. The [broker](../crates/kui-cli/src/remote/document/components.rs) receives one launcher-provisioned loopback endpoint, applies the existing link scheduler, and passes bounded records to the app. Incoming events wake the viewer. Local timeouts schedule the debounce, delayed delivery and reconnect. Closing a grant drops the real socket and pending inbound queue and invalidates the previous send callback. A cut permits retries. A revocation does not. Neither can recall a write already accepted remotely.

Drawing, animation, ordinary input targeted at a component, and reading the pack's own assets are inherent to this UI. The viewer should enforce bounds on all four. Permission UI should describe consequences outside that boundary, such as sharing a draft with a service. A trusted app launch and a network grant have separate lifetimes.

The [prototype service](../scripts/folio.py) exchanges length-prefixed records over plain loopback TCP. The first record is `FOLIO/01` plus a display name. A write carries a base revision and UTF-8 text. The server commits only at the current revision. It broadcasts a snapshot, acknowledges the author, or returns the current note on a stale write. One submission is outstanding per client. The local edit can advance while awaiting acknowledgement. The pack keeps the submitted text as well as the base and draft so it can recognize a lost acknowledgement on the next snapshot.

## Limits

- One note up to 60,000 bytes for sync, with whole-note writes after 320 ms of inactivity. The three-way merge handles edits to distinct fixed-position lines. Inserting, deleting or moving lines concurrently needs stronger merge semantics. The goal here is to preserve conflicting work for review. There are no live cursors or character-level CRDT.
- Local autosaves use atomic file replacement on the UI thread, with a 256 KiB snapshot cap. The UI reports when edits are only in memory. Files are under `target/folio-demo` by default. Use `--state PATH` for another workspace. Local identity is per user and pack digest. A pack update needs explicit migration. Do not use real private notes in the demo.
- Display names are test identities. The endpoints have no authentication or transport encryption. Before remote distribution, isolate semantic guests, define trusted viewer chrome, scope persistent data to an authenticated service and account, and test revocation during queued writes. The viewer must also handle malformed messages and enforce quotas independent of app cooperation.

In a second release run I revoked Bob's grant while the editor displayed **Sending…**. The simulator still had the write queued. The server observed Bob disconnect, Alice remained at revision 1, and Bob retained the change. On regrant Bob connected at revision 1 and committed revision 2 once. Both windows displayed revision 2. A separate state replay covered a lost acknowledgement with further local typing and a conflict restored from disk.

## Runtime comparison on matching work

The editor is Lua only. To compare guest runtimes, the [matched Lua game](../examples/wasm/solar-shift/matched.lua) implements the same procedural scene and input rules as [Rust compiled to Wasm](../examples/wasm/solar-shift/guest.rs). Both run in isolated workers, render 180 moving stars, seven obstacles or collectibles and a ship, cache a background, and emit the same size of typical display lists. The Lua guest uses the supplied drawing API and serializer. Rust fills the ABI buffer directly. These numbers compare the two real implementation paths, including serialization.

Run on macOS arm64 in release mode with Lua 5.5 and the wasmi interpreter. The benchmark needs the Rust wasm32-unknown-unknown target, uv and a release binary.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked -p kui-cli --features surface-wasm
uv run scripts/bench-surface-pair.py 3
```

The [driver](../scripts/bench-surface-pair.py) alternates runtime order, samples user + system CPU time and RSS from both processes during steady animation, and runs the same native headless input trace. Each cell is the median of three trials. CPU is percent of one logical core. RSS includes shared mappings and should not be summed to estimate unique physical memory.

| Rate | Runtime | Guest CPU | Viewer CPU | Guest RSS MiB | Viewer RSS MiB | Same paint |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 60 Hz | Lua | 0.734% | 1.788% | 11.89 | 19.06 | 540/540 |
| 60 Hz | Rust Wasm | 0.447% | 1.800% | 13.12 | 18.92 | 540/540 |
| 120 Hz | Lua | 1.422% | 3.366% | 11.88 | 18.31 | 1080/1080 |
| 120 Hz | Rust Wasm | 0.859% | 3.229% | 13.12 | 18.25 | 1079/1080 |

All timings in milliseconds, median / p95. Viewer work includes input dispatch and CPU frame construction. Worker round trip includes queueing, pipes, guest logic and encoding. The input trace gives the worker about 2.5 ms of actual lead before paint. No GPU presentation or OS input latency is included.

| Rate | Runtime | Viewer work | Worker round trip | Input to CPU output |
| --- | --- | ---: | ---: | ---: |
| 60 Hz | Lua | 0.256 / 0.310 | 0.143 / 0.182 | 2.729 / 2.780 |
| 60 Hz | Rust Wasm | 0.258 / 0.322 | 0.092 / 0.124 | 2.732 / 2.794 |
| 120 Hz | Lua | 0.243 / 0.333 | 0.136 / 0.184 | 2.719 / 2.803 |
| 120 Hz | Rust Wasm | 0.232 / 0.288 | 0.088 / 0.130 | 2.710 / 2.761 |

The compressed packs measured 1,878 bytes for Lua and 4,744 bytes for Wasm. Wasm saved about 40% of the guest CPU at the cost of about 1.2 MiB of worker RSS. At 120 Hz this saved 0.56 percentage points of a core in the worker. Almost all replies fit the same paint in either runtime. The frame deadline and viewer work matter more here than the guest language. The [earlier zero-lead run](remote-design.md#did-we-recover-the-extra-frame) shows how quickly this can change.

## Transport decision

For a first deployable document transport I would implement TLS over TCP first, with independently scheduled interactive and bulk traffic. Keep the protocol independent of that choice. In the [shop loss probe](remote-design.md#does-quic-protect-the-basket), separate TCP connections and separate QUIC streams delivered a basket change in about 45–46 ms. QUIC completed the font about 43 ms earlier under the same loss. The probe excludes connection establishment and shared bottleneck contention. The tiny basket difference cannot rank the protocols. Revisit QUIC once there is a measurable target for startup, sustained competing transfers or connection continuity that justifies maintaining a second transport.
