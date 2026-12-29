# Port Roast

Can a shop change its visual identity and pricing rules without changing the
native viewer? This prototype takes [Terminal Shop's](https://www.terminal.shop/)
idea of buying coffee through a command and tries it with Kui. All names,
products, artwork and prices here are fictional. No accounts, payments,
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

## Play during a cut

Press Ctrl+4 and then **Play Solar Shift**. Click in the new window to start,
move vertically to catch crystals and click to pause. The installed game has
its own process and frame clock. Closing the game re-enables Play. The shop
advertises only the ID. The launcher supplies the trusted local directory to
the viewer. Omit the mapping when connecting manually or use `--basic` to
skip this and the downloaded resources.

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
target/release/kui connect --mode document --local-app Solar-Shift=examples/lua/apps/solar-shift --resource-lock addons/kit/samples/shop/viewer-lock.json --resource-cache target/shop-cache --latency 350 --jitter 35 --kbps 256 --stats
```

This trusted loopback demo has a single shopper. The [SQLite ledger](ledger.lua)
keeps the active quote and all committed orders. Unreviewed quantities stay in
memory. Old quotes accumulate in the scratch file. Use a different path for
a fresh demo. The [experiment notes](../../../../docs/remote-checkout.md)
cover crash recovery and the proposed boundary for playable apps.
