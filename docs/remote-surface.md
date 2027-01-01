# Can a game keep running through a shop restart?

[Try Solar Shift in Port Roast](../addons/kit/samples/shop/README.md#fly-inside-the-shop).
The game runs on the viewer. Killing the server during flight replaces the
store document while the same guest continues to draw into its slot.

The [next experiment](remote-capabilities.md) uses an installed `.kui`
pack with a permission prompt by default. The observations below describe
the original directory version, still available via an explicit mapping.

The [protocol follow-up](remote-protocols.md) measures the cost of fetching
assets and explains what the launcher provisions locally.

## One placement, two lifetimes

The host sends an empty divider marked `local_surface = "Solar-Shift"`.
The viewer independently chooses a single installed directory with
`--surface Solar-Shift=examples/lua/apps/solar-shift`. Unknown or additional
placements remain dividers. The [viewer](../crates/kui-cli/src/remote/document/viewer.rs)
substitutes a local component at the first matching empty row. The host cannot
set guest properties, pass events to the game or select an executable path.

The [local extension](../crates/kui-cli/src/remote/document/surface.rs) owns
a separate Lua VM for the lifetime of the viewer. A user click loads the
unchanged [game](../examples/lua/apps/solar-shift/main.lua) and its sprites
from the local directory. The [adapter](../crates/kui-cli/src/remote/document/surface.lua)
supplies a clock, a measured viewport, local pointer coordinates, image
operations and frame requests. The game uses its existing portable view
loop. Its canvas shares the viewer's renderer, with no frame transfer over
the shop socket. Hide suspends its clock. Closing the viewer loses the game.

The page controls placement. Its scroll and clipping apply to the game.
The shop includes the same slot during startup, review and receipt display.
If a page removes the slot there is nowhere to draw. The VM remains in memory.
The first width estimate comes from the window until local layout reports
the actual width. The game runs only while the surface is open, including
when scrolled out of sight.

## What happened

* On the normal simulated link, the same flight survived two host kills.
  The second was during an 8.5 second cut. The score rose from one to two
  during that cut. Zooming the window changed the surface from 1000 × 372
  to 1668 × 470 and back with the score intact.
* On a second release run with 1100 ± 150 ms each way and 64 kbps, Play
  loaded the installed app while offline. After reconnect we killed the host
  again mid-flight and expanded to 1000 × 556 while disconnected. The new
  snapshot arrived with the same score and expanded state. No input from
  the game was needed by the server.
* With `--stats`, the adapter reports gaps between view timestamps when
  the preceding view requested another frame. During the slow restart, the
  last live sample was view 1087 at 12.49 s and the first live sample after
  reconnect was view 1810 at 18.52 s. The largest reported gap across those
  intervals was 11.3 ms. These are local update timings from one machine.
  They do not measure GPU presentation or end-to-end input latency.
* A headless input check moved the pointer to 15%, 85% and 25% of the
  canvas height across three viewport sizes. After 320 ms at each position
  the ship was at 15.6%, 83.5% and 26.3%, respectively.

## What still feels like a remote terminal?

An interactive shell over SSH is a useful analogy for any action whose
feedback requires the remote process. A smaller representation saves bytes.
It cannot remove waiting for the remote process to decide what happens
next. A remote quote still waits for a round trip. An idle or silently
stalled connection can still leave the client unsure what happened.

A better boundary is to ask which interactions can finish using just the
state already present. Local layout, typing and game ticks complete here.
A subscription can replace stale data with the latest version. An order
needs its own durable identity and a recoverable result. Keeping these
lifetimes separate makes reconnecting a way to refresh the page without
having to recreate the entire interaction.

This experiment still uses one ordered stream. A hard socket cut exposes
failure promptly. Slow progress without a close, large queued transfers
ahead of a receipt, and stale data that looks current deserve separate
tests. A useful next experiment would deliberately stall delivery without
closing the socket, show the age of pending operations and bound queues.

## Limits

One trusted app, one surface and a subset of the portable canvas API. Both
VMs run on the same UI thread. Expensive or hung guest code can block the
viewer. A separate VM supplies a state boundary only. Keep third-party
executables out until a restricted execution environment, resource limits,
focus and permission handling, and independent failure recovery exist.
The earlier `--local-app` launch still offers a separate native window.
