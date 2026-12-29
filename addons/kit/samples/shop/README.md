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
3. While offline or online, switch to [Shell](shots/shell.png) or [Bulk](shots/bulk.png). The same
   cart survives. This selection stays local in the new viewer. Shell is a visual treatment. It accepts no commands.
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
KUI_RESOURCE_DIR=addons/kit/samples/shop/resources target/release/kui serve addons/kit/samples/shop --mode document
target/release/kui connect --mode document --resource-lock addons/kit/samples/shop/viewer-lock.json --resource-cache target/shop-cache --latency 350 --jitter 35 --kbps 256 --stats
```

This is a trusted single-viewer loopback app. The host stores one cart and its
current phase in memory. The receipt is an application screen. It has no
durable ledger or external payment service. The viewer can show an older
amount while quantities synchronize. The [design assessment](../../../../docs/remote-priorities.md)
covers transfer sizes, compatibility tests and current limits.
