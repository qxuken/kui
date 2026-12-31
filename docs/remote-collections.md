# What belongs in a remote Kui viewer?

The [durable operation experiment](remote-operations.md) extends this design across host restarts and includes the pending write in the reconnect request.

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

### Earlier single-viewer results

- In the release viewer at 350 ± 35 ms each way and 256 kbps, the first
  compressed document was 6,834 bytes. Preloading print, proofs and general
  added 2,994 bytes over three replies. The print edit receipt was 306 bytes.
  These are single observations on repetitive synthetic data.
- During a 60-second cut I followed a thread link, switched workspaces,
  edited print row 12 and kept independent studio and print drafts.
  After reconnect the outbox emptied while studio stayed on #999991.
  Returning to print showed the confirmed edit and its original draft.
- Run `lua examples/lua/tools/collection-probe.lua` with Lua 5.5. One
  run of 2,000 offline warm selections issued zero requests. Median CPU time was
  0.48 ms and p95 was 1.11 ms for selection plus Lua view construction.
  The [probe](../examples/lua/tools/collection-probe.lua) stubs geometry
  and measurement. It does not measure keystroke-to-display latency.
  With 20 unsent appends and a cold selection, that page was requested
  first and all 20 writes reached their original source.
- The [viewer test](../crates/kui-cli/src/remote/document/viewer.rs)
  exercises the same row ID in two collections and a late conflict.
  The [wire test](../crates/kui-cli/tests/document.rs) retries an earlier
  accepted edit after a newer one and verifies the newer text survives.

## Two writers on one host

Run `python3 scripts/compare-remote.py --chat --pair --offline 25000 --stats`.
The [walkthrough](../addons/kit/samples/chat/README.md) uses two independent
socket connections to a single authoritative Lua model. Both cases below
were exercised with native release viewers.

| Failure | What Alice learned | What both viewers showed |
| --- | --- | --- |
| Alice and Bob edited r0. Alice saved offline with F4. Bob committed r1. | Her base was stale. Review restored her draft alongside Bob's version. | Bob's r1, then the manually combined r2 after Alice saved again. |
| Alice committed r1. F6 discarded her reply. Bob saw r1 and saved r2 while she was gone. | Her original write was accepted at r1. No conflict or second write was needed. | Bob's r2 after reconnect. |

The two cases have similar symptoms on Alice's side. Her socket closed
and the text on the host differs from hers. Comparing values cannot tell
her whether her edit committed. The operation receipt answers that question.
The subscription tells her what to display now.

### 1. The selected key is a subscription

A watch carries a source key, the cached page starts, a resume clock
and an operation ID identifying this generation. A selection paints from
cache and replaces the interest independently of the write queue. Only
the selected source gets live row changes. On return the viewer resumes
from that source's last installed clock. The host projects changes for
each viewer so reaction totals agree while each sees their own selection.

The Lua probe exercises the exact 128-change retention boundary. After
128 updates to one row the host returns one current row. After 129 it
replaces just the requested page and the tail in that test. Row positions
still double as IDs. The directory is fixed and six pages per source
can still add up to substantial memory across many sources.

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

### 2. Write outcomes are independently recoverable

This section describes a manually started Nightshift host without a journal. The [comparison launcher](../scripts/compare-remote.py) now uses [bounded receipts](remote-receipts.md). It requires review for expired decisions. In the original in-memory trial, Nightshift records decisions by actor, source and operation ID for the
lifetime of the host. A reconnect queries an uncertain write before
retrying. The host returns its original decision alongside the current
row. This also preserves a rejection across later writes. An unknown ID
is safe to retry in the same session because receipts never expire.
The [socket test](../crates/kui-cli/tests/document.rs) exercises a lost
reply, a later writer, rejection, private receipts and a selection change.

Receipts grow without a bound and vanish on process exit. Client names
are trusted labels. The host allows edits to any row. Conflicting text
requires review at whole-field granularity. Reactions use independent
per-actor booleans and leave the text revision alone.

[Bayou](https://courses.cs.washington.edu/courses/csep590/04wi/papers/terry-updateconf-bayou.pdf)
motivates checking assumptions at the authority.
[RIFL](https://web.stanford.edu/~ouster/cgi-bin/papers/rifl.pdf#page=3)
explains why retry records need a lifetime and durable storage. The
[sync notes](remote-research-sync.md) compare this with optimistic overlays
and the limits of whole-field replacement.

**Next test.** Persist the change and decision atomically. Restart the
server between commit and reply and expire old receipts deliberately.
Verify that the viewer can distinguish an expired outcome from a write
that never arrived. Measure how long it takes to show the first useful
row separately from the time it takes to drain the outbox.
