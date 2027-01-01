# Port Roast

Try [guest checkout](../../../../docs/document-sessions.md#guest-shop-and-checkout)
with a matching release build from the repository root.

```sh
python3 -B experiments/watch-fleet/documents.py --shop --desktop --demo-device
```

This variant uses a separate visitor ledger. You can browse without an
account. A saved visitor key lets the server remember your basket.
Sign-in applies to one quote. The experiments below
use the original single-shopper ledger.

The [bounded receipt demo](../../../../docs/remote-receipts.md) retains 64 decisions by default. Use `KUI_RECEIPT_LIMIT=0` for immediate expiry and `--rollback` to toggle a stale database with Ctrl+7. Keep the ledger’s `.witness` file with the live service.

Can a shop change its visual identity and pricing rules without changing the
native viewer? This prototype takes [Terminal Shop's](https://www.terminal.shop/)
idea of buying coffee through a command and tries it with Kui. All names,
products, artwork and prices here are fictional. No real accounts, payments,
customer details or shipping.

```sh
python3 scripts/compare-remote.py --shop --stats --offline 20000
```

The launcher builds a release CLI, runs a private loopback server and opens
one viewer. The default ledger lasts until you close the viewer. The link starts at
350 ± 35 ms each way and 256 kbps. F3 changes the profile. F5 compares local
quantity feedback with waiting for server confirmation. Ctrl+3 through
Ctrl+5 also work.

![Shelf with three coffee bags and a server basket summary](shots/shelf.png)

## Split traffic and local Wasm

```sh
python3 scripts/compare-remote.py --shop --split --drop-font --wasm --stats --offline 20000
```

This version needs Go and Rust's `wasm32-unknown-unknown` target. It drops
one font packet on a private simulated link. Play Solar Shift, then try
Ctrl+8 to switch between QUIC and TCP while the game runs. The
[design draft](../../../../docs/remote-design.md) includes standalone launch,
the shared-stream comparison and the measurements.

## Try the boundary

1. Press **Ctrl+4**. Select one bag of each coffee. The controls update
   locally. **Last synced basket** still shows the last server calculation.
   Review is disabled while offline. With the command above the cut lasts
   20 seconds.
2. On reconnect the host receives the quantities. One bag of each totals
   $60. The cheapest bag is free, so the total becomes **$42 USD**.
3. While offline or online, switch to [Shell](shots/shell.png) or [Bulk](shots/bulk.png). The same
   cart survives. This selection stays local in the new viewer. Shell is a visual treatment. It accepts no commands.
4. **Review order** asks the host for the itemized quote. **Edit basket**
   cancels that quote. **Place demo order** confirms only that quote.
   **Order again** restores the quantities for another review. **New basket**
   clears them.

## Recover a lost confirmation

Add `--ledger target/operations-shop.sqlite` to keep orders across launches.
Each new quote has a [durable operation ID](../../../../docs/remote-operations.md).
Press **Ctrl+6** just before **Place demo order** to drop the confirmation
and cut the link. On reconnect, compare the receipt with **Retry same operation**.
**Ctrl+7** restarts the host independently of the link.

## Kill the host during checkout

**Review order** saves an immutable quote. Both buttons under **Kill host**
attempt to place that demo order. Use them in this order to try both outcomes.

1. **Before commit** stops inside the transaction after the insert. The launcher
   kills the actual server process. After reconnect the same quote is ready
   for review and the saved order count is unchanged.
2. **After commit, before receipt** stops immediately after SQLite commits.
   No receipt has been published. The launcher kills the server, prints the
   order count and starts a fresh host on the same port after two seconds.
   The same viewer reconnects and shows the saved receipt.
3. **Retry same operation** sends the same confirmation again. Compare receipt
   number, quote number, UTC timestamp and saved order count.
4. **Order again** and **Review order** create a distinct opportunity to buy
   identical items. **Place demo order** saves a second order.

Ctrl+4 only cuts the link. Ctrl+3 still changes the simulated network profile.
The fault controls require the launcher. To reopen the ledger after quitting
both processes, pass the same scratch file each time.

```sh
python3 scripts/compare-remote.py --shop --stats --offline 20000 --ledger target/port-roast-prototype.sqlite
sqlite3 -readonly target/port-roast-prototype.sqlite 'SELECT receipt, operation, placed FROM orders'
```

## Fly inside the shop

The launcher packs Solar Shift locally into a temporary `.kui`. The shop
supplies only a slot ID. **Play Solar Shift** shows the required permissions.
Decline leaves the game unloaded. Play without saves keeps it in memory.
Allow saves & play enables one 1 KiB high score file per pack digest in
`${CARGO_TARGET_DIR:-target}/shop-saves`. Stop ends that grant. The next launch asks again.
The default pack now runs in a child process. **Revoke saves** stops
persistence mid-flight. **Hang** spins the child until its 500 ms deadline.
**Heap limit** requests more than the allowed 24 MiB of Lua memory. Try
changing the shop theme while the worker is stuck. **Restart** asks again
and starts a fresh game. Only try this with trusted local code.

Compare the [worker measurements](../../../../docs/remote-worker.md) with
`python3 scripts/compare-remote.py --shop --inline-guest --stats`.

Click the sky to launch, move vertically to catch crystals
and avoid red mines. Click again to pause, resume or retry.

1. Resize the window, or use **Expand** and **Compact** above the playfield.
   **Hide** suspends the guest and **Show** brings it back.
2. Try Ctrl+4 while flying. The shop goes offline. You can also open and
   start the game during the outage if the shop has already loaded.
3. Press Ctrl+7 or F7. The launcher kills its own shop server, waits two
   seconds and starts another on the same port. Try this while disconnected.
   Compare the crystal count and game phase across the reconnect. The game
   keeps running, so a mine can still end the flight. Unreviewed carts are
   volatile. The ledger survives the restart.

```sh
# Optional real QUIC and TLS adapters, requires uv
python3 scripts/compare-remote.py --shop --transport --stats --offline 12000

# Slow connection used for the timing check
python3 scripts/compare-remote.py --shop --latency 1100 --jitter 150 --kbps 64 --offline 8500 --stats

# Compare the original separate-window launch
python3 scripts/compare-remote.py --shop --local-app Solar-Shift=examples/lua/apps/solar-shift
```

With `--transport`, use **Ctrl+8** to silently drop UDP. Watch the title
change from QUIC through Waiting for host to TCP + TLS. Give it about ten
seconds. Ctrl+7 restarts the shop on that route. Ctrl+8 again restores UDP
and forces a new attach. Only the local test adapter drops packets.
See the [transport and permission notes](../../../../docs/remote-capabilities.md).

The [original inline experiment](../../../../docs/remote-surface.md) and
explicit directory mappings share a UI thread with the page. With no approved mapping
the slot stays a divider. `--basic` skips local play and downloaded resources.

## What this tests

The [host](main.lua) owns products, the discount, quotes and receipt numbers.
The [view](view.lua) uses Kit settings, segmented controls, buttons, rows,
columns and text. A quantity is a draftable absolute assignment per SKU.
Every layout keeps its key and event payload. The checkout buttons are
online actions. Only the current review accepts confirmation. A different
promotion needs no viewer logic.

## Try the resource negotiation

Each command runs the same simulator. By default the viewer retains verified
content in `target/shop-cache`. The footer indicates which resources arrived
or were cached. The default shop works immediately with an orange prompt
icon, plain quantity controls and local fonts. A green mark and two small
green bars beside each control come from the signed package. Port Mono
replaces the data font independently.

```sh
# Cold cache. Cut during the font transfer, then resume
python3 scripts/compare-remote.py --shop --cold --disconnect-after 2100 --offline 4000 --stats

# Simulate a viewer supporting layout v1. Only the compatible font is used
python3 scripts/compare-remote.py --shop --layout-major 1 --stats

# No local approval for downloads
python3 scripts/compare-remote.py --shop --basic --stats
```

`--cold` uses a temporary empty cache for this run. Run the normal command
twice for reuse across processes. Legacy viewers ignore the signed offer
and keep the original server-side layout selector.

To launch separately from the repo root, start the host and viewer in
different terminals. The viewer lock comes from this checkout independently
of the network connection.

```sh
KUI_RESOURCE_DIR=addons/kit/samples/shop/resources target/release/kui serve addons/kit/samples/shop --mode document -- --db "$PWD/target/port-roast-prototype.sqlite"
target/release/kui connect --mode document --surface Solar-Shift=examples/lua/apps/solar-shift --resource-lock addons/kit/samples/shop/viewer-lock.json --resource-cache target/shop-cache --latency 350 --jitter 35 --kbps 256 --stats
```

This trusted loopback demo has a single shopper. The [SQLite ledger](ledger.lua)
keeps the active quote and all committed orders. Unreviewed quantities stay in
memory. Old quotes accumulate in the scratch file. Use a different path for
a fresh demo. The [experiment notes](../../../../docs/remote-checkout.md)
cover crash recovery and the proposed boundary for playable apps.
