# kui-document

Experimental document types and local bindings for the
[native comparison](../kui-cli/README.md#compare-document-and-quads).
The crate depends on Serde and JSON values. It has no Lua, N-API, window,
graphics or transport dependency.

## What crosses the link

The [host adapter](../kui-cli/src/remote/document/host.rs) captures the app's
view result before Kit expands it. Nodes carry a kind, data properties, named
child groups and events. An action ID identifies a mounted server handler.
The message template including its app-specific fields stays on the host.
The current profile requires unique keys for otherwise identical handlers
and uses placement paths for unkeyed nodes. An unmounted handler loses its ID.

For example, a search declaration has this shape.

```json
{
  "kind": { "Component": "kit/search" },
  "props": { "key": "query", "value": "" },
  "events": {
    "change": {
      "id": 7,
      "binding": { "property": "value", "field": "text", "draft": true }
    }
  }
}
```

The [viewer](../kui-cli/src/remote/document/viewer.rs) maps allowed declarations
back to local builder tables. The embedded Kit extension and Core handle
layout, hover, scrolling, text composition and selection. A change event
writes its `text` into the local `value` before layout. While an update is
outstanding the viewer coalesces further edits. A dependent action such as
Save flushes the latest values first. The host resolves the ID against its
active handlers and calls the app with the original message plus event data.

The [wire adapter](../kui-cli/src/remote/document/mod.rs) uses length-prefixed
JSON and zlib for snapshots. It reuses the quads transport workers, link
simulator and four-update credit limit. An applied snapshot ACK frees credit.
An echoed input sequence lets the viewer retire optimistic values without
overwriting newer typing. Each connection gets a fresh snapshot and a new
sequence of snapshot IDs. Text edits are drafts by default. A Lua handler
template can opt another value setter into offline recovery with
`remote_draft = true`. Use this only for idempotent assignments. The
[console](../../addons/kit/samples/server-console) demonstrates the distinction
between these settings and online-only commands.
The session number distinguishes app restarts and conveys no authority.

For ordinary document actions, `ack` reports the last input processed. An
optional `last_rejected` sequence on a snapshot identifies the latest stale
or invalid action the host ignored since the previous publication. It
survives coalescing when frame credit runs out. The viewer warns that some
changes were rejected. This hint is connection-local and can be lost on
disconnect. It cannot confirm an app-level save or replace a durable receipt.

The native viewer sends `Follow` to receive [incremental updates](../kui-cli/src/remote/document/patch.rs).
It receives a full root at connection start. Later changes can update
existing properties, replace a subtree, edit children by index, or prepend one row and optionally expire
the last. Each delta depends on the preceding published snapshot and
session. The network worker reconstructs the tree before the viewer overlays
pending edits. A missing base causes a reconnect. A client requesting
`Attach` still gets full snapshots, including the Node benchmark.

## Collection experiment

The [chat](../../addons/kit/samples/chat/view.lua) and
[release checklist](../../addons/kit/samples/checklist/main.lua) both use
a single `kui/collection` root. The same [viewer](../kui-cli/src/remote/document/collection.lua)
renders both documents. The host supplies a `layout` tree with an items slot
and an `item` template that applies to both provisional and confirmed rows.
Only ordinary rows, columns and text are needed in these trees.

| Declaration | Local behavior |
| --- | --- |
| `activate = {kind = "select", key = "b"}` | Select a source using its stable key |
| `activate = {kind = "select", field = "link"}` | Select the key held in the current row or source |
| `scope = {a = true, b = true}` | Include a node for these source keys |
| `activate = {kind = "edit", field = "title"}` | Bind the editor to a row while preserving its separate new-item draft |
| `slot = "items"` | Insert the scrollable viewport into the layout |
| `editor = "title"` | Hold a text draft under that name |
| `bind = "title"` | Read one literal field of this row into a text node |
| `metric = "queued"` | Display a viewer value, optionally with a prefix or suffix |
| `show = "failed"` | Include this node in a specific delivery state |
| `activate = {kind = "append"}` | Submit the current form as an insert or a field assignment when editing |
| `activate = {kind = "toggle", field = "done"}` | Flip a declared flag locally and queue the desired boolean |

Bindings have no expression syntax. Values never become declarations.
The host computes labels, colors, defaults, permissions and validation.
The viewer has a fixed set of interactions. There is no chaining of
actions, predicate language, general arithmetic or remote code loading.

The basic collection uses one opaque action ID and three request shapes.
`page` takes an aligned start index. `append` carries only a map of text
inputs. `set` carries a row ID, field name and boolean or text. Text edits
include a base revision. Each request carries a source key and operation
ID. The host validates requests against its own data and replies with the
same operation ID and a page, canonical row or error. Each sample deduplicates
appends for the life of the server. The viewer overlays pending values until
their receipts arrive. A flag can name a tally that follows its change.
Repeated unsent toggles cancel, while an in-flight assignment must resolve
before a later reversal can be retired.

The directory (`sources`) supplies opaque keys, metadata, and optional
preload hints. The host provides per-source `counts` and the initial key.
A document without a directory has a single implicit source. One view is
selected at a time. Selection never requires acknowledgment. Data requests
and replies are addressed separately from the active view. An operation
can reconcile a hidden row without changing the selected source.

Each source retains up to six cached pages, scroll position, form inputs
and one active row edit. The queue is shared and ordered. A missing
foreground page can go before unsent writes. An in-flight operation
finishes or retries first. Background preloads come last. The viewer
projects pending assignments over authoritative rows. A stale text edit
restores the host value and keeps the attempted text for review via Edit.

This prototype assumes a fixed directory, dense one-based IDs per source,
and a shared template. Keep the page size stable. Change `template_revision`
when a layout change invalidates height measurements. There is no support
for deleting or reordering rows or joining sources. The wire requires
matching builds.

### Shared collections

Nightshift opts in with `shared = true` and a host-side
`collection_exchange(actor, request)` handler. The document server
multiplexes up to eight viewers on one runner. Each has independent
frame credit, patch history, replies and one replaceable subscription.
Two additional request shapes use the same collection action.

* `watch(source, starts, since, op)` names the selected source, up to six
  cached page starts, the last installed source clock and a generation ID.
  The host includes the tail and pushes changes for this interest until
  replaced. The viewer ignores deltas for obsolete generations. Nightshift
  retains the last 128 changed row IDs per source. A larger gap replaces
  those windows. Switching sources paints locally even while offline.
* `recover(source, op)` looks up a write under the connection's actor in
  the current host session. A receipt preserves the original decision and
  revision. The accompanying row uses the latest server value. A missing
  receipt permits retry with the original ID on a non-journal host that keeps
  every decision for the session. A new host session resets that viewer.
  The Nightshift launcher uses a [bounded journal](../../docs/remote-receipts.md).
  Only an explicit negative lookup permits replay. An expired decision
  leaves the attempt available for review, even alongside a matching row.

See the
[research and experiments](../../docs/remote-collections.md).

## Node addon

The [Node experiment](../../docs/remote-node-experiment.md) renders real
Preferences documents, sends search input back to the Lua host and measures
updates against the existing addon. The [binary decoder](../kui-node/src/binary.rs#L1548)
already handles component names, properties and named child groups. Keep its
direct frame path for ordinary local rendering.

For a Node host, add an opt-in producer at the JS element tree before
flattening to frame opcodes. Translate supported declarations into the same `Node` contract,
keep JS callback closures in a host registry and return action IDs. Use the
same binding and reconciliation tests on documents from either producer.
The current native host adapter recognizes a fixed subset of Kit. Provider
metadata would be the place to share those binding rules with Node.

Before adopting this in the addon, measure allocations and end-to-end
latency in a windowed app. Local node keys, JS function identities, channel
handles and binary opcode versions are process or build details. The current
prototype requires matching builds and has no negotiated extension ABI.
