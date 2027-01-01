# Remote Kui after the inline game experiment

**Start with a way to detect stalled sessions, then schedule work by what
the user is waiting for.** The current shop already demonstrates two
problems a transport swap alone would leave in place. A quiet peer owns the
only seat until the host sees it go away. A tiny font download pays three
round trips. Both are testable on today's loopback connection.

## What the release host did

Run from the repository root. The [probe](../scripts/probe-remote-link.py)
starts a private shop with a temporary SQLite ledger and witness file. It takes about 33 seconds.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli
python3 scripts/probe-remote-link.py
```

**Attachment.** I left an acknowledged, idle viewer connected. A second TCP
connection succeeded and sent Attach. It received no bytes for 32 seconds.
Once the first socket closed, the replacement got a usable document in
56.4 ms. This measured healthy silence on loopback. It reproduces the
server's inability to distinguish a quiet peer from a vanished peer
until some traffic exposes the failure. A real one-way outage is still a
separate experiment.

The [shop host](../crates/kui-cli/src/remote/document/host.rs) stops
accepting while one unshared peer is attached. Its 30-second deadline
covers incomplete attachment or outstanding view credit. The
[client](../crates/kui-cli/src/remote/link.rs) has a two-second connect
timeout and then blocking reads. A successful connection alone is
insufficient evidence that the app is available.

**Asset delivery.** The [viewer](../crates/kui-cli/src/remote/document/viewer.rs)
requests the next [4 KiB block](../crates/kui-cli/src/remote/document/resources.rs)
after receiving the previous one. On the real host, both serial requests
and four queued requests reconstructed the same 720-byte layout and
11,740-byte font. The probe checked both digests. Request lengths were
122, 122, 125 and 125 bytes. Replies including framing were 728, 4,104,
4,104 and 3,556 bytes.

| Link | Current serial fetch | Four requests together | Time saved |
| --- | ---: | ---: | ---: |
| 350 ms each way, 256 kbps | 3.206 s | 1.094 s | 2.112 s |
| 1,100 ms each way, 64 kbps | 10.423 s | 3.777 s | 6.646 s |

These are **modeled transfer times** from the measured frame sizes, starting
when the offer is available. Each direction serializes bytes independently
and adds its one-way delay. No jitter, loss, competing traffic, handshake,
verification or rendering time. The four replies arrived in request order in this fixture. Chunk replies currently contain only
a tag and bytes. Include a transfer ID and offset before allowing arbitrary
concurrency, cancellations or resumption. Keep validating data before use.

## The session contract comes first

An interactive shell over SSH is a useful comparison wherever local
feedback has to wait for a remote decision. Mosh shows the benefit of
skipping obsolete display states while preserving input history
([paper, sections 2–3](https://mosh.org/mosh-paper.pdf)). Kui also knows
which inputs are replaceable, which belong to a durable intent, and which
can finish entirely on the viewer. A dropped link should have a different
effect on each.

| User question | Evidence to use | Response to silence |
| --- | --- | --- |
| Can the host hear me? | Last matching probe reply or response to my request | Show the age of the last successful round trip and try to reattach |
| Is this view current? | Host progress through a subscription revision and the revision installed here | Keep the last usable view visible and mark it stale |
| Did my order go through? | A result for this shopper's durable operation key | Keep it unresolved until lookup returns a result |
| Can I keep playing? | The local guest still owns its frame clock, input and assets | Keep playing regardless of the shop's status |

* **Probe both directions.** Negotiate a nonce echo. When ordinary
  traffic gives no round-trip evidence, send a small probe with a bounded
  deadline that accounts for recent delay and queueing. A stream of incoming
  logs can mask a broken uplink. Have both ends check progress and expire
  abandoned peers. Use a warning before declaring failure, and back off
  reconnects with jitter. Keep old peers on their existing behavior.
  [OpenSSH server-alive settings](https://man.openbsd.org/ssh_config#ServerAliveInterval)
  and [gRPC keepalive](https://grpc.io/docs/guides/keepalive/) explain the
  distinction between connection liveness and service health.
* **Report progress on quiet views.** Use a cheap revision report like
  [etcd watch progress](https://etcd.io/docs/v3.6/dev-guide/interacting_v3/#watch-progress).
  A still-valid page can go hours without edits. On attach, refresh action
  IDs from a full document. For large collections, resume a scoped revision
  only when the host retains that exact history. Otherwise replace that
  range, as with an [expired Kubernetes watch](https://kubernetes.io/docs/reference/using-api/api-concepts/#efficient-detection-of-changes).
* **Separate receipts from replaceable state.** The current
  [patch decoder](../crates/kui-cli/src/remote/document/patch.rs) requires
  the preceding base and the collection host embeds the next reply in
  the view. Coalesce unsent changes before encoding. Preserve replies
  independently. After a timeout, reconcile using the [shop ledger](remote-checkout.md).
  A new attempt at the same intent needs the same key. A deliberate new
  purchase needs a new key. See [AWS on safe retries](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/).

## Where a different transport would help

| Choice | Where I would use it | What still needs solving |
| --- | --- | --- |
| Framed TCP | Keep the current loopback baseline. Use an established TLS stack for a networked comparison | Queued bytes and loss can delay unrelated work on one ordered stream |
| Direct QUIC | Native experiment with separate reliable streams for control, operation results, ordered subscription changes and cancellable bulk reads | The application must prioritize work. Streams share congestion and connection credit. Migration still requires a live connection |
| HTTPS | Cacheable, immutable bundles and large assets. HTTP/3 is an option where available | The viewer must know which content and runtime it trusts |
| WebTransport | Revisit if a browser client needs a matching session interface | Adds an HTTP-based deployment and negotiation path |

[QUIC applicability](https://www.rfc-editor.org/rfc/rfc9308.html#section-4)
explains isolation across streams. [Stream scheduling](https://www.rfc-editor.org/rfc/rfc9000.html#section-2.3)
and [path migration](https://www.rfc-editor.org/rfc/rfc9000.html#section-9)
are separate concerns. Use [ALPN](https://www.rfc-editor.org/rfc/rfc9001.html#section-8.1)
for a native binding. Keep application feature negotiation inside Kui.
Reserve [unreliable datagrams](https://www.rfc-editor.org/rfc/rfc9221.html#section-5)
for hints that can expire. Keep mutations out of [replayable early data](https://www.rfc-editor.org/rfc/rfc8446.html#section-8).
See also [HTTP/3 requests](https://www.rfc-editor.org/rfc/rfc9114.html#section-4)
and the [WebTransport over HTTP/3 specification](https://datatracker.ietf.org/doc/draft-ietf-webtrans-http3/).

**Test scheduling first.** Bound queued bytes per class and overall.
Reserve room for probes and receipts, serve visible reads promptly and
give background transfers a minimum share. At 64 kbps a 4 KiB block takes
512 ms to transmit. A 1 KiB scheduling quantum costs 128 ms. The
bandwidth-delay product for a 2.2 s round trip is 17,600 bytes. Try a
24 KiB transfer window with 1 KiB scheduling opportunities, then measure
queue delay under contention. A larger window must not put the entire
backlog into the socket before the scheduler can reconsider priority.
Compare [HTTP/2 flow control](https://www.rfc-editor.org/rfc/rfc9113.html#section-5.2)
and [HTTP priority scheduling](https://www.rfc-editor.org/rfc/rfc9218.html#section-10).

## How Solar Shift ships today

The [launcher](../scripts/compare-remote.py) supplies
`--surface Solar-Shift=examples/lua/apps/solar-shift` with an absolute path.
The [page](../addons/kit/samples/shop/view.lua) supplies a divider tagged
with the ID. A missing mapping leaves that divider in place. Play loads
9,315 bytes of Lua source and a 385-byte sprite sheet from the viewer's
filesystem. Only the [adapter](../crates/kui-cli/src/remote/document/surface.rs)
is compiled into the viewer. The [signed resource offer](../addons/kit/samples/shop/resources/manifest.json)
covers a layout and a font. Even `--cold` assumes the game is present.
The [offline flight](remote-surface.md) proved continuity after local provisioning.

In a temporary copy with just those two files and a minimal
`kui.config.lua` (name Solar Shift, ID `dev.kui.prototype.solar-shift`,
version 0.1.0, entry `main.lua`), I used [kui pack](../crates/kui-cli/README.md#shipping-an-app)
with `--format kui`. The archive measured 5,109 bytes. The standalone
runner rendered its launch screen with `kui run <archive> --shot <path>`.
The inline loader takes a directory and does not accept this archive.

**For the next prototype**, keep the no-Lua-on-the-wire constraint by
provisioning the trusted game with the viewer or installing it independently.
Use a local registry mapping publisher, app, version, digest and runtime
compatibility to an approved installation. A page may name an entry.
It cannot grant execution rights. A downloaded source-bearing archive would
still transfer Lua. A separate URL or signature does not change that.
The existing [archive manifest reader](../crates/kui-runner/src/archive.rs)
evaluates Lua. Avoid using it to inspect untrusted offers. The current guest
shares the UI thread and has no sandbox suitable for third-party games.

For a future package channel or large passive assets, fetch a small object
in one request. For larger interrupted downloads use a strong ETag with
[If-Range](https://www.rfc-editor.org/rfc/rfc9110.html#section-13.1.5).
Append only a matching 206 with the expected
[Content-Range](https://www.rfc-editor.org/rfc/rfc9110.html#section-14.4)
and total length. A full 200 replaces the partial file. Verify the complete
digest against the approved identity before installation.

## Next experiment

1. Hold upload, download and both directions independently for 3, 12 and
   45 seconds without closing either socket. Bound buffers, preserve byte
   order and drain at the simulated rate. Compare against a healthy idle
   page and a slow database with a responsive application loop.
2. Interrupt the reply after checkout commit, switch cached channels and
   keep flying. Record false disconnects, detection time, recovery to a
   confirmed revision, unresolved operation age, duplicate orders, peak
   queued bytes, p95 receipt latency and gaps between requested game updates.
3. Compare serial TCP, scheduled TCP and independent QUIC streams under the
   same load. The existing [simulator](../crates/kui-cli/src/remote/link.rs)
   orders complete records. For loss and reordering, use a packet-level
   setup such as [netem](https://man7.org/linux/man-pages/man8/tc-netem.8.html).
   Adopt QUIC if it measurably improves tail latency or roaming recovery
   after the application bottlenecks are removed.
