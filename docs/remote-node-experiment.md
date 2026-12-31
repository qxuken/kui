# What a remote Kui document buys us

**Follow-up.** The [Harbor console](../addons/kit/samples/server-console)
now exercises the server-management case. The native viewer can subscribe
to deltas, including prepend and trim for a rolling log. The measurements
below used the full-snapshot path, which remains available via `Attach`.

**Try an installed client for server management first.** An operator could connect to several machines with one viewer. Each machine describes its own settings, diagnostics and actions. The viewer handles gestures with the installed toolkit. A server can add a field using existing components without shipping a new client. A new widget or device capability still needs an agreed interface, a fallback or an upgrade.

The [Preferences demo](../crates/kui-cli/README.md#compare-document-and-quads) shows why the split matters. During a disconnect you can resize, select text, edit and scroll the material you have. You cannot get new search results, browse another page or confirm a save. The viewer shows an offline notice and counts local drafts. It can lose them on exit, session replacement, field removal or a conflicting edit. A warning on reconnect tells you when restoration failed. A durable outbox and conflict recovery are separate work.

In one paired release run, the first General screen at 1040 × 760 used **32,392 bytes** for quads with their resources and **2,307 bytes** for a document with 14 actions. At 256 kbit/s that works out to 1,012 ms and 72 ms of link occupancy respectively, before propagation. This is a cold view with Kit already installed. Quads can send small deltas later. In this run, the host published another full document on each change. Neither number includes installation, a protected connection or app startup.

## What Node can already do

The [experiment](../examples/node/tools/document-bench.mjs) starts a release Lua Preferences server on loopback with temporary settings. It translates the initial document to the existing JS element format, renders it with installed Kit, clicks the search field using the accessibility tree, types `sync` and sends the emitted action ID and text back. It checks that the server returns the search view. No Lua travels across the link.

Run from the repository root with the release addon and CLI. Each process runs the whole experiment and cleans up its test server.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked -p kui-cli -p kui-node
node examples/node/tools/document-bench.mjs
```

### Costs per forced headless layout

Apple M3 Pro, macOS arm64, Node v24.22.2, release build. Times are milliseconds, lower is better. Each cell is the median of five process means, each with 60 warmups and 500 measured frames per path. Paths are interleaved with rotating order. The update interval counts frames, not seconds. Stable rows measure reuse after the first install.

| View | New revision | Local | Cached | Document | Edit |
| --- | --- | ---: | ---: | ---: | ---: |
| Preferences | Stable | 0.407 | 0.359 | 0.358 | — |
| Preferences | Every 10th frame | 0.477 | 0.433 | 0.451 | — |
| Preferences | Every frame | 0.494 | 0.492 | 0.616 | — |
| Chat, 40 rows | Stable | 0.080 | 0.045 | 0.045 | 0.045 |
| Chat, 40 rows | Every 10th frame | 0.079 | 0.049 | 0.060 | 0.049 |
| Chat, 40 rows | Every frame | 0.080 | 0.080 | 0.184 | 0.084 |
| Chat, 200 rows | Stable | 0.354 | 0.192 | 0.193 | 0.193 |
| Chat, 200 rows | Every 10th frame | 0.358 | 0.209 | 0.260 | 0.209 |
| Chat, 200 rows | Every frame | 0.357 | 0.356 | 0.833 | 0.360 |

With a change every frame, the extra time for a full Preferences revision ranged from 24.5% to 25.4% across runs. For 200 chat rows, full snapshots cost 131–138% extra. Editing a single row cost 0.4–1.5% extra. That edit was **74–81 bytes** versus **1,949–1,969 bytes** for the compressed synthetic feed. Real messages will compress differently.

Average cost can hide a stall. At one revision every ten frames in the 200-row feed, the median run p95 was 0.841 ms for full documents, 0.357 ms for edits and 0.384 ms locally. The full-document path had a lower average than local because it reused nine frames, yet its slowest frames took longer.

- **Local** calls [Ctx.frame](../packages/kui/index.js#L357) with a prebuilt JS tree. This includes normal option handling and encoding. It excludes constructing the app view.
- **Cached** encodes a prebuilt tree only when the revision changes. Each layout still calls `frameBinary`.
- **Document** inflates compressed JSON on each revision, parses and translates the tree, then uses the same cache. This is an experimental JS adapter for the fixtures.
- **Edit** inflates a synthetic keyed change to one visible chat message. It updates the indexed row in memory and still re-encodes the whole local tree. This format exists only in the benchmark. The production of edits, gaps, replay and conflict handling are outside the measurement.

Widths cycle from 1040 to 956 at height 760 and scale 1. Stable Preferences uses General. The changing case alternates General and search. Chat uses 40 or 200 repetitive rows, with a single message changing. Before timing, the script checks warnings and compares captured RGBA bytes between paths at two widths and both revisions. These checks compare Node paths with each other. They do not establish that every Lua component is portable.

The timer covers synchronous work through the native frame call. Socket I/O, server work, app view generation, GPU presentation, and the pixel checks are outside it. The script logs compressed record bytes including a four-byte length, and separately the uncompressed size of the local typed arrays. The latter never cross the socket.

### Consequences for the addon

The [windowed addon](../crates/kui-node/src/lib.rs#L2375) already retains the binary view for redraws such as hover and resize. The headless cache comparison shows the cost of repeated JS submission. A window already reusing its tree cannot claim that saving again.

Keep the binary API for local applications. A useful addition would be an optional document adapter at the JS element boundary. On a Node server, keep callbacks in a host registry. On a viewer, validate provider and property schemas, apply shared draft rules, then submit only changed views. This experiment exercises Node as a viewer. A Node producer and shared reconciliation are still proposals.

## Where it fits

Browsers already have local interaction, [offline caches through service workers](https://developer.mozilla.org/en-US/docs/Web/API/Service_Worker_API/Using_Service_Workers), and frameworks such as [LiveView](https://hexdocs.pm/phoenix_live_view/Phoenix.LiveView.html) with server-rendered diffs and [local ownership of focused inputs](https://hexdocs.pm/phoenix_live_view/bindings.html). The advantage worth testing is how cheaply a team can expose existing Kui tools through one installed viewer. We measured no browser performance, public Internet behavior or media playback.

| Application | Good role for a document | Separate concern |
| --- | --- | --- |
| Server console or shop back office | Settings, forms, permissions and workflows | Keep logs, metrics and large inventories in bounded, paged streams |
| Chat | Rooms, actions, moderation tools and layout | Maintain a local composer and message cache. Resume by cursor, deduplicate sends and distinguish pending from accepted. |
| Video library | Search, playlists, comments and player placement | Stream encoded media from a media server or CDN to a local player. Keep playback controls local. [Media Source Extensions](https://developer.mozilla.org/en-US/docs/Web/API/Media_Source_Extensions_API) illustrates the browser equivalent. |
| Calls | Room controls, roles and tile placement | Use a dedicated media stack such as [WebRTC](https://developer.mozilla.org/en-US/docs/Web/API/WebRTC_API). Capture permission, mute and playback belong on the device. |
| Public shop | A companion client for frequent users | Keep shareable, indexable product pages in HTML. See [Google's rendering guidance](https://developers.google.com/search/docs/crawling-indexing/javascript/javascript-seo-basics). Confirm orders and payments explicitly. |

### Decision before Internet deployment

Keep this prototype on trusted loopback. It has one retained app, an unauthenticated socket, a fixed vocabulary and no durable recovery. The [interface proposal](remote-interfaces.md) covers version negotiation and scoped operations. For a public service, use an established protected transport such as [TLS 1.3](https://www.rfc-editor.org/rfc/rfc8446.html#section-1), authenticate both the session and its resumption, authorize each operation, isolate users and bound resource consumption.

A useful next trial is a server console with a live log and a settings form. Build the same interaction in a thin web client. Under identical link profiles, compare cold and warm launch, input-to-paint p95, confirmed-save latency, bytes per minute, memory per session and work to add a field. Cut the link during a save and require an unambiguous outcome. This would test the product case directly.
