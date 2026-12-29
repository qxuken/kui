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
one viewer. Close the viewer to discard the session. The link starts at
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
3. Switch to [Shell](shots/shell.png) or [Bulk](shots/bulk.png). The same
   cart survives. Shell is a visual treatment. It accepts no commands.
4. **Review order** asks the host for the itemized quote. **Edit basket**
   cancels that quote. **Place demo order** confirms only that quote.
   **Order again** restores the quantities for another review. **New basket**
   clears them.

## What this tests

The [host](main.lua) owns products, the discount, quotes and receipt numbers.
The [view](view.lua) uses Kit settings, segmented controls, buttons, rows,
columns and text. A quantity is a draftable absolute assignment per SKU.
Every layout keeps its key and event payload. The checkout buttons are
online actions. Only the current review accepts confirmation. A different
promotion needs no viewer logic.

A release run transferred a 2,384-byte compressed initial document with
five actions. The pouch illustrations use layout nodes. The viewer resolves
font lists locally. No font files, app Lua or shop plugin were transmitted.
This observation excludes the installed viewer and any future media.

This is a single-viewer app. The host stores one cart and its current
phase in memory. The receipt is an application screen. It has no durable
ledger or external payment service. The viewer can show an older amount
while quantities synchronize. Changes to the layout require a round trip.
See [font and package experiments](../../../../docs/remote-assets.md) and
[the twenty critiques](../../../../docs/remote-challenges.md).
