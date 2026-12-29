# Switching channels on a slow link

**Let the viewer switch among cached views and tell the host what to refresh.** Try this on loopback TCP first. [Nightshift](../addons/kit/samples/chat/README.md) now caches up to six pages per source. Its [request loop](../crates/kui-cli/src/remote/document/collection.lua) waits for one reply at a time. The original writes-first version could delay a missing page behind 20 queued writes by about 14 seconds at 350 ms each way. That is a latency estimate. The [new replay probe](../examples/lua/tools/collection-probe.lua) checks that a newly selected page goes first when the writes have yet to be sent.

## What to keep ready

[Matrix's Element X report](https://matrix.org/blog/2023/09/matrix-2-0/) describes visible placeholders when scrolling fetched room entries on demand. Its [Simplified Sliding Sync proposal](https://github.com/matrix-org/matrix-spec-proposals/blob/main/proposals/4186-simplified-sliding-sync.md#lists-and-subscriptions) combines a range of rooms with subscriptions to specific room IDs and separate history limits. [Coda §4.3.1](https://www.cs.cmu.edu/~satya/docdir/kistler-tocs-coda-1992.pdf) combines recent use with explicit preferences when deciding what to cache for disconnection.

For Kui, try a small initial directory, then fill in searchable names and unread summaries in the background. Subscribe to the selected channel by stable ID even if it leaves the visible list. Within a byte budget, keep a renderable page around the last reading position for pinned and recently visited channels, including the matching item template. Keep drafts and queued writes separately so page eviction cannot lose them.

The installed collection viewer can switch among host-declared targets and restore scroll position and drafts locally. Next, mark cached rows stale and show gaps explicitly. Send the latest desired channels and ranges with a monotonically increasing generation. Cancel obsolete reads at the host and reject old generations at the viewer, including replies to the first A in A → B → A. Switching views must leave outstanding writes and their receipts intact.

## What to resume

[Redis partial resynchronization](https://redis.io/docs/latest/operate/oss_and_stack/management/replication/) checks a history ID and offset against a bounded backlog. [Mosh §2](https://mosh.org/mosh-paper.pdf) skips intermediate terminal states while preserving input history. Apply both ideas selectively.

- Keep the [fresh document root](../crates/kui-document/README.md#what-crosses-the-link) on reconnect to renew action bindings. Its connection-local snapshot numbers cannot identify cached pages. After reauthorizing access, offer the selected page's collection ID, range, history ID, template revision and last applied data revision. Resume from that exact base when retained and cheaper, otherwise replace just that page. Invalidate denied data. Refresh other pages lazily.
- Coalesce unsent summaries. Recompute a patch from a known base before skipping predecessors. Keep operation results keyed by operation ID outside replaceable state. The [sample host](../addons/kit/samples/chat/main.lua) stores only one latest reply, so simply allowing concurrent requests risks overwriting a receipt.

## What to send next

Allow a visible read alongside ordered writes. Reserve a small bounded queue for cancellation, acknowledgments and receipts. Divide remaining bandwidth between visible pages, pending writes and prefetch using [weighted deficit round robin](https://web.stanford.edu/class/ee384x/EE384X/papers/DRR.pdf). Give each active queue a byte allowance per round and carry unused allowance forward while backlogged. This gives background work progress even during continuous scrolling.

Limit outstanding bytes per queue and overall. Return chunk credit when buffers are freed and acknowledge a revision only after installation. At 256 kbit/s, 64 KiB takes about 2.05 s to serialize, versus 32 ms for 1 KiB. Reconsider priority between chunks and [limit bytes already handed to TCP](https://blog.cloudflare.com/http-2-prioritization-with-nginx/). Smaller chunks cost framing overhead. If packet loss still stalls independent reads, test [QUIC streams](https://www.rfc-editor.org/rfc/rfc9000.html#section-2). [Stopping a stream](https://www.rfc-editor.org/rfc/rfc9000.html#section-3.5) still charges late bytes against connection credit.

## Experiment to separate the delays

Use studio and print as cached A and B and launch as uncached C. Use its 12-second cut, switch A → B offline, queue 20 appends, then select C on reconnect with 64 KiB of background work ready. Compare identical caches and payloads over TCP with serialized requests, independent reads and writes, then independent requests plus paced chunks. Repeat with an empty outbox.

Measure time to paint B, time from reconnect until C shows current data, last receipt time and wasted bytes. Require correct channel contents and one committed row per append. If independent requests remove the outbox delay, keep them. Add pacing if it reduces C's 95th percentile wait without starving writes. The [simulator](../crates/kui-cli/src/remote/link.rs) schedules ordered records, so a transport comparison needs a separate packet-loss test.
