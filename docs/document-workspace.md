# Native workspace under load

One window displays two server-owned documents on one authenticated guest connection. The shop and basket have separate view trees and action registries. Editing a quantity in either changes the same server basket. A third stream can carry a 1 MiB test download. The host can renew the visitor admission without interrupting any of them.

## Run the demo

From the repository root on a Mac or Linux machine with the native build prerequisites and Python 3, run

```sh
cargo build --release --locked --target-dir target -p kui-cli --features document-sessions
python3 -B experiments/watch-fleet/documents.py --shop --viewer --workspace --demo-device
```

To try [a dedicated connection for exports](split-transfers.md), prefix the Python command or the direct viewer command with `KUI_SPLIT_BULK=1`. With `--stats`, the viewer prints the cumulative number of bulk connections opened on the current origin when a transfer ends. A busy or older server can cause the viewer to fall back to the primary during setup. The two connections still share the simulator bandwidth.

The driver starts a loopback shop and viewer with a disposable account. Close the window to end the demo. With a running compatible shop, use `kui connect "$SHOP_LINK" --workspace basket --stats` with a complete trusted guest link. The [launcher](../experiments/watch-fleet/documents.py) starts on profile 2. A direct CLI invocation starts without shaping unless given simulation flags.

1. Select **Test transfer** or press **F6**. Change quantities while the progress indicator advances. Both panes show the host result. The main view owns browser sign-in and final order confirmation.
2. Press **F3** to cycle profiles. The simulation is shared across the whole connection. In default mode leave the transfer running to see the host adapt its block size to delivery feedback. Bytes already queued can still delay the next edit.
3. Press **F4** on a connected workspace. The two views keep their last applied content during the outage and reopen using independent cursors. A transfer stops on disconnection and requires an explicit restart. A missing secondary export leaves the main pane usable.
4. Watch the renewal messages under `--stats`. The lab sets the host's `KUI_DEMO_ORIGIN_LEASE_SECS=6`. The normal period is 900 seconds.

[Workspace code](../crates/kui-cli/src/remote/document/viewer/workspace.rs) mounts a separate Lua bridge for each native root. The application code stays on the server. The roots share a Kit extension, physical connection and simulator. The layout stacks below 780 logical pixels. The pane names and transfer button are experimental. There is no tab manager or sharing across processes.

## Scheduling and admission

The [origin protocol](document-origin.md) still multiplexes documents and latest-value watches. These changes are opt-in through a guest origin. Use matching builds. Existing single-document joins and private mTLS keep their fixed admission.

- A parent `Renew` replaces the once-per-second parent probe in new clients. The host checks the connection's existing visitor membership, disabled marker, profile presence and server-clock deadline. At or beyond half of the live period it sets the deadline to now plus one period. The TLS pump and host share that deadline. Expired or revoked admissions fail closed. A legacy parent `Probe` keeps its original response and cannot renew. Both use `KPE1` for an ordinary echo. Only an extension returns `KRN1` with the matching sequence. An old host cannot interpret `Renew`.
- This extends live guest admission. It does not rotate a credential, reauthenticate an account, extend a checkout approval, change the pin, or refresh identity-provider tokens. Disabling visitors or dropping the profile ends the connection once observed. A healthy visitor can continue renewing indefinitely. An absolute maximum lifetime and mandatory reauthentication are policy decisions still to make.
- `asset/NAME` can read only a named immutable string in the app's `session_assets` table. **Every visitor can read these exports.** The table is unsuitable for private files. The host admits one active asset per connection with a 4 MiB limit. The sample uses repeated catalog bytes. The client verifies the transport payload and discards it. Nothing is installed or executed.
- `Open` for an asset carries a schedule name. The routed `KAT1` payload contains a little-endian u32 offset, u32 total length, 32-byte SHA-256 digest and block bytes. The receiver checks contiguous offsets, a constant length and digest, and the final hash. The digest comes from the same server and supplies no independent publisher identity. `Applied` carries a cumulative block number. Cancellation closes that logical port. A stalled transfer has a 30-second idle limit.
- The [host scheduler](../crates/kui-cli/src/remote/document/host/origin.rs) puts scheduled bulk work after ready foreground frames. It gives an eligible bulk stream a turn after three foreground data deliveries. Control replies and selected data share a 32-frame pending queue. Priority affects selection before enqueueing. The [driver](../crates/kui-cli/src/session/origin.rs) permits five ports and reserves part of its 64-slot command queue for closes, probes and active senders. Bytes already in TCP cannot be preempted.

| Policy | Block | Credit | Maximum outstanding payload | Selection |
| --- | ---: | ---: | ---: | --- |
| [Adaptive](adaptive-scheduling.md), workspace default | 1–16 KiB | 4 | 64 KiB | Foreground first |
| Wide comparison | 32 KiB | 2 | 64 KiB | Frame rotation |
| Scheduled, unlimited or above 1,024 kbit/s | 16 KiB | 4 | 64 KiB | Foreground first |
| Scheduled, 1–1,024 kbit/s | 3 KiB | 4 | 12 KiB | Foreground first |

The original scheduled comparison uses the configured simulator bandwidth at transfer start. Only the fleet driver selects that comparison today. By default the viewer requests `adaptive` on every test download. The optional second connection uses fixed 16 KiB blocks with four credits. An older server can reject the stream, so use matching builds. The wide mode is a reference implementation for this test. The previous origin had no bulk stream.

## Original fixed-policy release trial

The x86-64 Ubuntu server ran the shop. Alice used the Mac and Bob used arm64 Linux. Both ran concurrently through the [public gateway](public-documents.md) and on the LAN. The public path used a dedicated Cloudflare Tunnel route to the Mac gateway, a lab DNS answer and pinned guest TLS inside WSS. Profile 0 adds no shaping. Profile 2 adds 100 ± 35 ms per direction at 256 kbit/s on a single shared lane each way. The simulator acts on application frames. It does not inject IP loss.

Each cell below combines ten edits per client. The timer starts before the two previous acknowledgements and the quantity change. It stops when both updated replies have been decoded by the native fleet client. These are closed-loop request times. They exclude painting, local prediction, Python checks and admission. The native window was tested separately. Transfer time includes opening the stream, waiting for the first block and verifying the final hash. Each transfer column combines two complete downloads.

| Route | Profile | Idle median ms | Wide median ms | Scheduled median ms | Wide seconds | Scheduled seconds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| LAN | 0 | 165.7 | 96.4 | 94.8 | 1.22 | 1.17 |
| LAN | 2 | 482.7 | 2,053.1 | 421.4 | 33.15 | 34.84 |
| WSS | 0 | 342.2 | 354.9 | 357.7 | 5.23 | 5.50 |
| WSS | 2 | 1,216.7 | 2,047.9 | 573.5 | 33.50 | 52.92 |

On the shaped public path the median for both panes fell **72%** with scheduling. The transfer took **58% longer**, about 19 KiB/s instead of 31 KiB/s. The nearest-rank p95 fell from 2,093 to 1,447 ms, but the maximum increased from 2,113 to 3,344 ms. On the shaped LAN the median fell 79% with a 5% longer transfer. With no added shaping, the public median was essentially unchanged.

The comparison bundles priority, chunk size and credit. It cannot identify each change's contribution. Idle ran first. Alice then tested wide first and Bob scheduled first. The route varied enough that the idle median sometimes exceeded the loaded median. These small samples cannot establish that downloading helps latency or that tail latency is solved. The most useful next experiment is to estimate a send window using observed delivery and queueing, then compare that with fixed credit on changing links.

The [edit trace](../experiments/watch-fleet/traces/workspace.csv) records bytes received before and after each pair. All 160 loaded edits started and ended during their transfer. The [transfer trace](../experiments/watch-fleet/traces/workspace-transfer.csv) records 16 completed downloads plus eight idle controls. The clients observed 119 renewals across the 24 connections. They waited for at least two renewals per connection and probed both original ports. This accelerated test does not establish multi-hour reliability.

An earlier run ended with unexpected EOF on both clients during the final shaped public transfers. The cause remains unknown. That version used smaller scheduled blocks, a read-only basket and different heartbeat handling. Its partial results are excluded. The final run used the editable basket, charged heartbeat replies on the shared downlink and completed without retry. No single change has been shown to prevent the earlier failure.

## Reproduce and review

Build `kui-watch-fleet` alongside the session-enabled runner and install the [browser fixture](document-origin.md#try-it). For local measurements run

```sh
python3 -B experiments/watch-fleet/documents.py --shop --oidc --workspace --samples 10
python3 -B experiments/watch-fleet/documents.py --shop --oidc --workspace --skip-timings
```

For three hosts, append the corresponding `--workspace` flags to the gateway trial in [public documents](public-documents.md). The second command exercises checkout and browser handoffs separately. The first prints EDIT and DONE records. Exclude any edit with a completed transfer at its start or end from loaded comparisons.

The native Mac smoke check opened both documents via the public link, started and cancelled a transfer, observed renewals, cut the connection and rejoined both views. Initial compressed replies were 3,526 and 981 bytes. Unchanged reconnect replies were 97 and 98 bytes. Native UI tests route clicks on identically keyed controls in wide and stacked layouts. A separate fleet test edits from the basket and verifies the catalog, then checks the reverse direction. The public checkout trial passed cancellation, single-use browser launch, restart, revocation and exactly one order.

| Review hat | Finding and resolution |
| --- | --- |
| Authorization and resource isolation | Hash lazily on the first scheduled block, cap credit, interrupt blocked reads on cancellation and revalidate membership at renewal. Test expiry, revocation, bounds and malformed blocks. |
| Native integration | Disable cuts before a dial completes. Disambiguate F6 help. Preserve old heartbeat replies and require matching hosts for renewable clients. |
| Measurement | Count only in-flight edits, measure download completion, charge heartbeat replies to the shaped link and distinguish native decode from screen updates. |
