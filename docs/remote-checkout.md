# What should survive the loss of a shop server?

[Run Port Roast](../addons/kit/samples/shop/README.md#kill-the-host-during-checkout)
to try the experiment. The shop uses ordinary document actions. The viewer
still has no order, pricing, or payment logic.

## Use the quote as a durable operation key

The shop has a useful constraint. The shopper may approve a given quote once.
Two identical baskets may be two legitimate purchases. A hash of the basket
would collapse them. A transport sequence number would change on reconnect.

* On review, the host saves item names, quantities, unit prices, discount and
  total, then points the shopper's current checkout at that quote in the same
  transaction. A reviewed quote is immutable.
* On confirmation, the host checks the current quote ID and looks up its
  receipt. A new order has a unique constraint on the quote ID. The row
  itself holds the receipt number and timestamp, so there is no interval
  where an order exists without its receipt.
* On restart, the host joins current checkout, quote and order. An active
  quote without an order returns to review. If the ledger cannot be read,
  checkout is blocked and the shopper can recheck. The app never infers
  success from a socket acknowledgment or replays a click.
* Dismissing a checkout clears the active pointer. Orders remain on disk.
  A subsequent review allocates a new operation even for an unchanged cart.

The viewer can substitute plain `offline_text` on a text node while the
link is down. This lets a shop explain uncertainty next to the amount.
The viewer owns the separate connection indicator and disables online
actions. Receipt recovery also works with viewers that ignore this property.

## Observations from the release build

The launcher runs the usual 350 ± 35 ms per direction, 256 kbps simulator.
A private marker tells it when to kill its own host. The checkout task
stays suspended so even a slow supervisor cannot race a successful reply.
The viewer remains open. In a separate process probe we drove the same
document actions and inspected SQLite after each kill.

| Action with one of each coffee | Result |
| --- | --- |
| Kill after insert in the open transaction | Zero orders. Quote 1 returns at $42. |
| Kill after commit before publishing anything about the result | One order. PR-0001 for quote 1 at $42. |
| Confirm the same operation four more times | Same row, timestamp and receipt. |
| Review the identical cart again and send confirm twice | Two orders total. PR-0002 belongs to quote 2. |
| Restart again | The latest receipt returns. Both immutable snapshots remain. |
| Open an unreadable database path | Order status unknown. Only a recheck is offered for checkout. |

**Scope the guarantee to a surviving database.** This is one local shopper,
one outstanding checkout and one SQLite effect. Draft quantities before
review are volatile. Device loss, database loss, multiple identities and
payment processing are outside the experiment. A production service would
need a stable shopper identity, an authorized lookup by operation ID, a
retention policy and a way to reconcile external effects. A processor could
have accepted a payment even if our host died before recording it.

For a general protocol, carry a stable operation reference with a domain
result and let the client ask for that result after a new session. Where the
server cannot issue the key in advance, persist a client-generated key with
the exact intent before its first send. Reject reuse with changed inputs.
After retention expires, report unknown and support reconciliation. Never
turn an unknown outcome into a fresh purchase. For this shop the persisted
active quote already supplies the lookup, so a new wire opcode can wait.

## A playable page

The [inline follow-up](remote-surface.md) is now the default in the shop.
The original separate-window experiment uses one optional property, `local_app`.
The viewer checks the ID against its own explicit `--local-app ID=DIR`,
draws a native Play control and starts the trusted local app in another
window on user activation. The document supplies no paths, flags, code or
game inputs. We launched [Solar Shift](../examples/lua/apps/solar-shift/README.md)
during a 20-second socket cut. This is a separate native process with normal
local permissions. It provides no sandbox for downloaded games.

For a catalog of games, I would make **one embedded app surface** the
reusable viewer extension. Each game would be a guest with its own local
clock, state and lifetime. Here is the smallest next experiment.

1. Replace the separate window with a bounded surface backed by a local
   child process. The viewer supplies size, scale, visibility, focus and
   input in local coordinates. Composite the latest complete frame, allow
   dropping older frames, and give Escape back to the viewer. Handle audio,
   accessible controls and pause on hide explicitly.
2. Keep package delivery separate from the page. The catalog names publisher,
   app, version, runtime and content digest. Reuse caching and resumable
   downloads. Show a poster and compatibility message before approval or if
   the runtime is missing. Keep executable packages out of the layout loader.
3. Start with installed games. Before accepting third-party games, build
   a restricted runtime with per-game storage, resource limits and explicit
   grants for network and other I/O. A publisher signature alone grants no
   permissions. Keep the store account and checkout handles outside the guest.
4. Test by disconnecting mid-flight, resizing, restarting the page server and
   crashing the game independently. A game should keep playing while the shop
   reconnects. The page should survive a guest crash. Send only explicit
   events such as a score submission or a save request across that boundary.
   Multiplayer could use a separate game connection.

This keeps two distinct responsibilities visible. A component interprets
document properties. A playable app owns a simulation and presents a surface.
