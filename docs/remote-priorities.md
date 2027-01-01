# Remote Kui after Port Roast

**Keep the native document viewer small enough that a missing resource is an
ordinary state of a usable screen.** The most valuable change in the shop was
local layout selection. Downloading brand assets was secondary. The most
important open problem remains knowing the outcome of a write after a crash.

The [checkout follow-up](remote-checkout.md) now exercises both crash
points with a single shopper. The weights below record the earlier assessment.

## Where I would invest

The weights allocate the next 100 engineering hours by judgment. They are
a proposed tradeoff across the [twenty challenges](remote-challenges.md),
not measured returns. They assume another trusted prototype. Remote access
outside loopback requires its own deployment work before any pilot.

| Hours | Decision | Evidence and next gate |
| ---: | --- | --- |
| 25 | Keep keyed local state, selections and presentation | The three layouts share a basket offline. Next try sorting, filtering and evicting records with an unsaved edit. Restore focus and selection by identity. Avoid a bespoke variant format per screen. |
| 25 | Make write outcomes durable | The chat distinguishes an accepted edit from a stale one. Kill the host after commit, recover the original result or an explicit unknown, and test retention. An external processor needs its own reconciliation. |
| 15 | Keep per-feature compatibility and fallback | A layout mismatch left the font, controls and quote intact. Test units and field semantics across versions. Reject a missing essential contract before enabling its action. |
| 10 | Harden bounded asset delivery | Hash-checked cache and resumption worked. Test byte budgets, eviction, stalled storage and several concurrent assets. Measure p95 time to input feedback and receipt under load. |
| 10 | Validate fonts and accessibility | Local roles work immediately. Restrict downloadable faces to vetted assets until sanitizing, fixed-width reflow, large text, bidirectional labels and screen reader focus pass. |
| 15 | Establish real user benefit | Compare a repeated wholesale order and server console against cached web equivalents. Include installation, authoring, support and false confidence about checkout status. |

**Defer** executable downloads, public registries, a general expression
language, automatic text merging and a transport migration. The shop's
promotion still lives entirely on the host. Quads remain useful as a
reference and potentially for specialized drawing. Keep Node adapters
optional. Use separate media infrastructure for video. Revisit any of
these decisions when a specific workflow or measurement justifies it.

**Before a public pilot**, budget separately for authenticated transport,
user and app authorization, per-user session isolation, quotas, trusted
viewer chrome, independent provisioning of publisher policy, revocation,
asset parser isolation and operational support. A signed manifest authenticates
only the listed resources. The document and loopback connection are still
unauthenticated. The footer is an experiment readout inside the app.

## What was measured

[Try it](../addons/kit/samples/shop/README.md) on native release builds
using the same latency, jitter, bandwidth and socket-cut simulator as chat.
These are individual observations on one machine.

| Experiment | Result |
| --- | --- |
| Previous single-layout shop | 2,384 B cold document in the earlier run |
| New fallback screen, three local layouts and signed offer | 3,804 B compressed cold document with five action IDs. The extra 1,420 B cost about 44 ms of serialization at 256 kbit/s. |
| Switching layout | Four local rebuilds took 235–332 µs with zero requests, including an offline switch. This excludes input dispatch, layout, painting and display time. An older viewer still needed the host and reported an 802 ms response on a 350 ms each-way link. |
| First resource install | 720 B of signed-manifest-covered component data and 11,740 B of font data. Counts are payload only. No downloads are required to edit the cart. |
| Cut at 34% of font | The first 4,096 bytes stayed in memory. The layout package came from disk and only the remaining 7,644 bytes were requested after reconnect. In-flight bytes lost during the cut are excluded. |
| Warm reconnect | Both resources were rechecked and reused, with zero additional resource requests. The document was still transferred. |
| Cold layout v1 viewer | Declined the v2 package, kept the original prompt icon and plain quantity controls, requested only the v1 font. |
| Control identity | One offline selection per SKU, then Shell, reconnect, Bulk and Shelf. The host quote listed one Wake, Relay and Idle with an $18 discount and a $42 total. |
| Previous binary | The old viewer ignored the offer and used built-ins with host-driven switching. The new viewer attached to the previous host and app without requiring an offer. Both used DOC1. |

## Implementation boundary

* [The host](../crates/kui-cli/src/remote/document/host.rs) keeps the ordinary
  screen as a complete fallback. Alternate layouts contain keyed slots in
  place of interactive controls. The [local projection](../crates/kui-cli/src/remote/document/presentation.rs)
  reuses those controls and checks that their action IDs match before swapping.
  It leaves the authoritative delta base alone. The selection lasts across
  reconnects to the same session. The prototype has one selector per screen.
  Alternate layouts are inline, so keep them small. For large presentations
  prefer cached templates or local theme tokens.
* [Resource negotiation](../crates/kui-cli/src/remote/document/resources.rs)
  is an offer followed by a selective pull. The initial snapshot includes
  a signed manifest. The viewer checks the locally pinned publisher, Ed25519
  signature, per-artifact SHA-256 pins, sizes and exact supported major.
  It asks only for missing compatible bytes by entry, major, digest and
  offset. The host checks the requested version and identity. One chunk
  up to 4 KiB is outstanding. It goes through the same simulated link,
  independently of document patch bases and operation acknowledgments.
  Stop-and-wait limits throughput. This is viable for small optional assets.
  It has no common-version search, cross-protocol bridge or general provider ABI.
* The two exports in the layout package are a seal and a rail around the
  existing segmented control. Allowed geometry is bounded. A single content
  slot can host the original control. The package cannot supply handlers,
  files, Lua, native code or a replacement interaction. Optional mismatches
  leave the base controls in place.
* A viewer checks complete bytes before use and writes verified assets
  through a temporary file to a digest-named path. Cache hits are rechecked.
  Incomplete transfers survive a same-process reconnect at the same
  digest. There is no partial-file persistence, eviction or background
  disk worker. The catalog allows eight assets of up to 128 KiB each.
* [Port Mono](../addons/kit/samples/shop/resources/OFL.txt) is a renamed
  subset of the repository's Fira Mono Medium test face. Registration uses
  the viewer's Core session. The family is prepended to Kit's data role.
  The demo trusts only the specific pinned font bytes. There is no general
  font sanitizer or protection against layout movement during a swap.
* [Rebuilding fixtures](../scripts/build-shop-resources.py) rotates the
  ephemeral signing identity and overwrites the local test pins. No private
  key ships in the demo. The launcher passes a local lock from the checkout.
  In deployment the viewer would obtain trust policy independently from
  the resource server. See the [broader design](remote-assets.md).
