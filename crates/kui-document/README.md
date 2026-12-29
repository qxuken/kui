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
| `slot = "items"` | Insert the scrollable viewport into the layout |
| `editor = "title"` | Hold a text draft under that name |
| `bind = "title"` | Read one literal field of this row into a text node |
| `metric = "queued"` | Display a viewer value, optionally with a prefix or suffix |
| `show = "failed"` | Include this node in a specific delivery state |
| `activate = {kind = "append"}` | Snapshot the named inputs, display the row and clear the inputs |
| `activate = {kind = "toggle", field = "done"}` | Flip a declared flag locally and queue the desired boolean |

Bindings have no expression syntax. Values never become declarations.
The host computes labels, colors, defaults, permissions and validation.
The viewer has a fixed set of interactions. There is no chaining of
actions, predicate language, general arithmetic or remote code loading.

The transport carries one opaque action ID and three request shapes.
`page` takes an aligned start index. `append` carries only a map of text
inputs. `set` carries a row ID, field name and boolean. Each has an operation
ID. The host validates requests against its own data and replies with the
same operation ID and a page, canonical row or error. Each sample deduplicates
appends for the life of the server. The viewer overlays pending values until
their receipts arrive. A flag can name a tally that follows its change.
Repeated unsent toggles cancel, while an in-flight assignment must resolve
before a later reversal can be retired.

This is one append-only collection per window with dense one-based IDs
and up to six cached pages. The layout may use fixed-height blocks and
wrapping text inside stacks with one flexible column. Keep the page size
and item shape stable within a session, or change the template revision
(`template_revision`) for a layout change. There is no support for
arbitrary sorting, deleting confirmed rows, joining collections or
resolving concurrent writers. The wire format requires matching builds.

## Node addon

The [Node experiment](../../docs/remote-node-experiment.md) renders real
Preferences documents, sends search input back to the Lua host and measures
updates against the existing addon. The [binary decoder](../kui-node/src/binary.rs#L1542)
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
