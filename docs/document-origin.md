# One guest connection, independent views

This experiment asks what happens if a running native app keeps one guest connection open while its views come and go. The shop exports a catalog and checkout document, a separate basket document and two latest-value subscriptions. Browser launch is a correlated request on the main document. The browser and identity provider still use HTTPS.

See the [native workspace follow-up](document-workspace.md) for a two-pane viewer, renewable guest admissions and interruptible transfers. The measurements below describe the earlier implementation.

## Try it

Use a matching host and client with `document-sessions`. Follow the [guest setup](document-sessions.md) or use a [trusted gateway link](public-documents.md). With the sample shop, open either view from a shell with the complete trusted guest URL in `SHOP_LINK`.

```sh
kui connect "$SHOP_LINK" --origin-document main
kui connect "$SHOP_LINK" --origin-document basket
```

Each command runs a single viewer. Close the first window before trying the other command. Separate processes dial independently, and the host permits only one primary connection at a time for the same stored visitor. An optional [bulk connection](split-transfers.md) can fetch public exports while that origin is live. The native [origin driver](../crates/kui-cli/src/session/origin.rs) owns a connection and returns local sockets for logical streams. The [two-client fleet](../experiments/watch-fleet/src/document.rs) exercises all four concurrently in each client. To reproduce locally with the disposable browser fixture, use the lab prerequisites in [public documents](public-documents.md).

```sh
cargo build --locked --target-dir target -p kui-cli -p kui-watch-fleet --features document-sessions
npm ci --ignore-scripts --prefix experiments/watch-fleet/oidc
python3 -B experiments/watch-fleet/documents.py --debug --shop --oidc --origin --samples 2
python3 -B experiments/watch-fleet/documents.py --debug --shop --oidc --origin --skip-timings
```

The first trial measures document opens. The second skips those loops and runs checkout, including a comparison of browser launch methods. For a release trial on three hosts append `--origin --samples 3` or `--origin --skip-timings` to the existing gateway trial command. Use a fresh lab per invocation.

## Ownership and recovery

- Admission still binds one app, one authority, one pin and one guest. After native admission the opt-in client sends `KUI-DOC1`, then the framed JSON string `"Origin"`. An existing client still uses its normal join. There is no automatic negotiation or downgrade. A new origin currently waits for admission before it opens streams.
- Only the [server app](../addons/kit/samples/shop/visitors.lua) can export views. `doc/main` uses `session_view`. One other `doc/NAME` uses `session_documents[NAME]` and sets `ctx.document` for its `session_update` handler. Two `watch/NAME` streams can read JSON values from `session_subscriptions[NAME]`. Names use 1–24 ASCII letters, digits, underscores or hyphens. Each target can be open once per connection. There is no client-supplied Lua, source grant or arbitrary watch endpoint.
- A document has its own action registry, input sequence, delta base and revision history. The host refreshes controls before invoking them. A successful update invalidates sibling projections. Subscription functions run when opened or invalidated and on observed context or parent revision changes. External changes invisible to these triggers need explicit integration. Subscription values can skip intermediate states. Use a durable log for events that must all be delivered.
- Every open gets a fresh increasing nonzero 32-bit stream ID. A logical replacement closes the old incarnation. Late frames cannot reach the new one. The application retains each last applied base and supplies its own optional `[epoch,revision]`. Use the [existing document rules](document-sessions.md#resuming-a-guest-view) for unchanged, changed or full responses. A matching subscription gets `same:true`, otherwise it gets the current value, including JSON null. Receipt of a frame alone never proves that the user saw it.
- A physical cut stops all streams. The caller redials and chooses which targets and cursors to restore. The fleet issues all four opens before reading the replies. It checks an unchanged main view and total, a patched basket and a replaced count in one recovery. The GUI reopens its selected document. A stream ID, an action sequence and a cursor have different lifetimes. None authorizes an operation.
- The browser launch request requires a published main stream and the existing visitor-bound pending interaction. Its serial pairs the reply with the initiating socket. A pending sign-in can survive a logical or physical reopen until expiry. A lost launch reply needs another user gesture. Neither the browser request nor checkout is automatically replayed. Cancellation, account mapping, scope, order receipts and revocation remain with the existing host and app. Revoking an account removes its approval and controls while the guest can keep browsing. Expired guest admission cuts the whole origin. Closing a stream alone does not revoke shared authority.

## Experimental framing and limits

Each packet starts with a little-endian 32-bit payload length. A client sends JSON such as the following, one object per packet.

```json
{"Pipe":{"stream":1,"command":{"Open":{"target":"watch/count","cursor":null}}}}
{"Pipe":{"stream":1,"command":{"Applied":1}}}
{"Pipe":{"stream":1,"command":"Close"}}
```

The server wraps the inner payload in `KMX1` and a little-endian stream ID. The inner payload is an existing compressed DOC1 view, echo or browser reply, or `KVS1` followed by JSON with `id`, `session`, `revision` and either `value` or `same`. The optional [local app bridge](local-replicas.md) uses `call/NAME` and a `KRP1` JSON reply. Empty payload resets one stream. `KNO1` rejects an unavailable target. Input commands keep the 16 KiB limit with 128 extra bytes for the envelope. Watch values have a 64 KiB budget including reserved header space. Documents keep the existing 4 MiB expanded budget.

The [host scheduler](../crates/kui-cli/src/remote/document/host/origin.rs) rotates across ready streams, selecting at most one new data frame per turn. One outstanding delivery per stream bounds queued state and allows coalescing. Holding back count credit does not hold back the basket, total or browser launch. A 30-second outstanding delivery can reset its stream. A parent probe runs every second. The host lease is eight seconds and the client echo deadline is 15 seconds. Logical traffic cannot renew the parent lease. The original Probe-only clients redial at the 15-minute admission boundary. Current origin clients use the renewable path described in the follow-up.

The driver limits each port to four outgoing commands awaiting physical flush and four queued incoming data frames. The current driver has room for another 16 small echo replies. The original 48-slot writer reserves space for active streams, closes and probes before accepting more opens. A saturated open returns a transient busy error. The host limits its pending queue to 32 frames. Invalid outer framing, exhausted connection budgets or a transport failure can take down all streams. A blocked TCP write and a slow Lua callback still delay siblings. The scheduler rotates frames, with no byte fairness guarantee. Active streams retain live trees and a previous sent base per document. Secondary documents consume entries in the existing 16-projection cache. No memory, battery, high fan-out or long idle soak claim follows from this trial.

## Measurement method

The x86-64 Ubuntu shop served Alice on the Mac and Bob on arm64 Linux. Both clients ran concurrently. LAN uses pinned native TLS. WSS goes through the public hostname, Cloudflare Tunnel and a gateway on the Mac with the same pinned guest TLS inside. The lab supplied a public DNS answer for the trial hostname. Both users and the issuer were disposable. The browser ran on the Mac with a local HTTPS Keycloak fixture. It exercised a real OIDC flow without a production tenant.

Each [trial](../experiments/watch-fleet/shop.py) warms the visitor, checks unknown targets, changes quantities twice while withholding count credit, checks sibling updates, tries an unrelated cursor and cuts the physical connection with mixed cursors. The timed operations all use current cursors. The four modes rotate order by cycle. The [raw timings](../experiments/watch-fleet/traces/origin.csv) include the physical generation within each client, path and profile. Only a redial or single join increments it. On reuse the edge flag describes the existing pool's handshake.

| Mode | What the native timer covers |
| --- | --- |
| single | Existing batched single-document join on a fresh connection with warm guest TLS |
| one | Replace the main stream on a live connection with its three siblings still open |
| redial | Reconnect one warm origin and open four targets, through the last decoded reply |
| reuse | Reopen all four targets on an existing connection, through the last decoded reply |

The timer ends after decompression and JSON parsing in the native probe. It excludes the 350 ms retirement wait before a redial, failure detection, Python assertions, control remount and painting. These are headless measurements. The simulator shapes application frames after connection setup. Profile 0 adds no delay. Profile 2 adds 100 ± 35 ms one way at 256 kbit/s. The fleet uses one shared lane per direction for all logical channels. Jitter sequences persist on a live connection and reset on a dial. The standalone GUI keeps its existing per-window simulator. Neither test injects IP loss or models TCP retransmission. Treat profile 0 as the cleaner comparison of connection overhead.

## Release results

Three runs produced 288 timed operations. Each cell gives the median in milliseconds and the observed range for 18 samples, three cycles per visitor per run. The first run preceded the rapid-replacement guard. The second and third used the guard. Builds and tests overlapped parts of the first two runs. The third ran without those jobs.

| Path | Profile | single | one | redial | reuse |
| --- | --- | --- | --- | --- | --- |
| LAN | 0 | 153.2 (33–591) | 13.4 (12–17) | 165.0 (31–1,206) | 13.5 (12–18) |
| LAN | 2 | 236.7 (189–427) | 210.6 (206–238) | 345.5 (301–698) | 279.2 (258–289) |
| WSS | 0 | 1,286.8 (590–2,400) | 169.2 (158–678) | 1,243.2 (816–3,158) | 213.2 (158–624) |
| WSS | 2 | 1,057.5 (826–2,091) | 420.9 (351–659) | 1,588.4 (1,076–2,909) | 461.6 (423–1,084) |

Across the public tunnel, reusing the connection reduced the median for four current streams by 83% on profile 0 and 71% on profile 2. Reuse won all 36 paired four-stream comparisons on WSS. Replacing only the main document won 35 of 36 public comparisons against a fresh batched join. Its median fell by 87% and 60% respectively. On the last run alone, unshaped public medians were 1,517 ms vs 169 ms for one document and 1,549 ms vs 202 ms for four streams.

The single-document result on slow LAN was mixed. The first run regressed slightly (209 to 213 ms), and only 11 of 18 pairs improved overall. New connections varied enough across runs that one public median was smaller with added delay. Compare modes within each path and profile. Do not infer a latency benefit from adding delay. The four-stream baseline is one redial with four concurrent opens. This experiment did not compare against four separate simultaneous admissions, which the same guest cannot perform.

### Browser and checkout

[Paired handoff samples](../experiments/watch-fleet/traces/origin-handoff.csv) come from two additional WSS checkout runs under profile 2. Each ran three alternating comparisons per visitor, Alice then Bob. With all four streams open, the median time from an explicit native request to a validated launch URL was **568 ms** on the main stream (363–1,290 ms) and **1,038 ms** through a separate connection (781–2,671 ms). Reuse won all 12 pairs. The timer excludes the preflight probe, browser navigation, user consent and token exchange. The earlier single-document browser channel already avoided the extra dial. This comparison shows that benefit survives sharing.

Both public checkout runs passed cancellation, cross-visitor rejection, single-use launch checks, restart, account revocation and one order. The second additionally replaced the originating document while the browser waited for consent, probed the original three siblings, rejoined the pending interaction over a new physical connection and exercised a stale checkout action before returning display credit. A pending approval survived. No saved browser tab, resumed HTTP exchange or automatic retry of a gesture was involved.

### Review and decision

| Reviewer perspective | Finding | Resolution and check |
| --- | --- | --- |
| Host and authorization | Withheld credit could leave stale controls actionable. A large view could kill the writer. Live updates sent full roots. | Revalidate before dispatch, reset only the affected stream and retain the per-stream delta base. Covered by stale checkout, oversized frame and reconstructed basket tests. |
| Native runtime and UX | Bursts or replacement churn could exhaust shared queues. Wrapping an edit could exceed the old limit. Unknown targets retried. | Reserve writer capacity, hold per-port permits through flush and budget the envelope separately. Tests pause the writer and exercise a maximum-sized command and 40 replacements. Real Mac viewer checks opened basket and main separately and stopped after an unavailable target. |
| Measurement | Current cursors alone missed divergent recovery. A browser success alone gave no handoff comparison. | Exercise a mixed cut, compare launch methods, record raw samples and distinguish live from redial timers. |
| Integration | Window sharing, revocation and connection lifetime were ambiguous. | Document the single-active-guest restriction, account demotion and the 15-minute admission boundary. |

Keep an origin around while related views are in use. Retain the batched single-document path for a one-off visit. A batched read-only first open on a new origin remains an open experiment. A live pool saves admission work only while it survives. These trials do not establish the cost of keeping many idle origins, the latency of automatic recovery after an unannounced network partition or the experience of a multi-pane desktop app.
