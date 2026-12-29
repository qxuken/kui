# What belongs in a remote Kui viewer?

**The useful boundary is who can decide the result.** A viewer already knows
the user's selection, draft and cached rows. It can paint that view immediately.
The host knows who can change a row, which rows belong in a query and whether
an edit committed. The protocol should make those decisions independently.

## What the experiment settled

[Run Nightshift](../addons/kit/samples/chat/README.md) with
`python3 scripts/compare-remote.py --chat --stats`. Its
[host view](../addons/kit/samples/chat/view.lua) describes two servers, five
channels and three threads. The [provider](../crates/kui-cli/src/remote/document/collection.lua)
understands one selected key and a directory of named collections. A button
can select a constant key or read a key from a field. A thread link and
Back use the same mechanism. The directory and item template stay on the
viewer. No application script or bytecode travels over the wire.

A selection changes which local cache, inputs and scroll position supply
the items slot. A submitted write captures the source, row, field and
operation ID. A delayed result changes the addressed collection even after
the user leaves. Editing an existing row borrows the composer while the
new-item draft stays separate. The previous boolean setter now also accepts
text with an expected revision. The host can return the authoritative row
and an error. Edit recovers the rejected text for review.

### Results and limits

- In the release viewer at 350 ± 35 ms each way and 256 kbps, the first
  compressed document was 6,834 bytes. Preloading print, proofs and general
  added 2,994 bytes over three replies. The print edit receipt was 306 bytes.
  These are single observations on repetitive synthetic data.
- During a 60-second cut I followed a thread link, switched workspaces,
  edited print row 12 and kept independent studio and print drafts.
  After reconnect the outbox emptied while studio stayed on #999991.
  Returning to print showed the confirmed edit and its original draft.
- Run `lua examples/lua/tools/collection-probe.lua` with Lua 5.5. One
  run of 2,000 warm selections issued zero requests. Median CPU time was
  0.48 ms and p95 was 1.11 ms for selection plus Lua view construction.
  The [probe](../examples/lua/tools/collection-probe.lua) stubs geometry
  and measurement. It does not measure keystroke-to-display latency.
  With 20 unsent appends and a cold selection, that page was requested
  first and all 20 writes reached their original source.
- The [viewer test](../crates/kui-cli/src/remote/document/viewer.rs)
  exercises the same row ID in two collections and a late conflict.
  The [wire test](../crates/kui-cli/tests/document.rs) retries an earlier
  accepted edit after a newer one and verifies the newer text survives.

This is a finite directory, a single visible collection and one trusted
viewer. Only cached content works offline. IDs still double as row positions.
The server holds receipts in memory and the transport serializes requests.
There is no live second writer, remote authorization, or durable host log.

## Two small extensions to test next

### 1. Make the selected key a subscription

Separate record identity from a position in a result set. Allow a view to
request a window of stable keys around an anchor and remember the revision
it has installed. On reconnect the host can send a delta from that revision
or a replacement window. Keep at most one unsent interest update per view.
Older reads may warm their own cache but cannot redirect selection.

[Element X's room-list experience](https://matrix.org/blog/2023/09/matrix-2-0/)
shows why fetching on first visibility can still expose gaps. The
[rendering notes](remote-research-rendering.md) compare Proxy Tk, LiveView,
RemoteViews and other systems. The [network notes](remote-research-network.md)
cover subscriptions, cache budgets and transport scheduling.

**Test it with a filtered inbox.** Open B, type offline, filter B out,
replace its old slot with A, then restore B after cache eviction. A must
never show B's draft. Delay a first request through A → B → A and verify
that the newest window wins. Bound retained bytes as the user visits
thousands of sources. This is where six pages per source will stop scaling.

### 2. Make operation outcomes independently recoverable

Keep one compact receipt per operation until the viewer retires it or an
explicit recovery window expires. Include the decision and commit revision.
A receipt can acknowledge success at revision 8 even if the row now shows 9.
Distinguish an expired or unknown result from rejection. Commit the outcome
alongside the change if the host needs recovery after a crash.

[Bayou](https://courses.cs.washington.edu/courses/csep590/04wi/papers/terry-updateconf-bayou.pdf)
motivates checking assumptions at the authority.
[RIFL](https://web.stanford.edu/~ouster/cgi-bin/papers/rifl.pdf#page=3)
explains why retry records need a lifetime and durable storage. The
[sync notes](remote-research-sync.md) compare this with optimistic overlays
and the limits of whole-field replacement.

**Test it with a dropped receipt and two writers.** Commit A, drop its
reply, let B supersede the field, then reconnect A. Require one commit
per writer, a successful outcome for A and B's current value throughout
recovery. Then allow a page read alongside outstanding writes. Measure
time to the first useful row and time to drain the outbox separately.

These experiments can use the existing TCP simulator. They test identity
and recovery before introducing another transport, application-specific
client code or an expression evaluator.
