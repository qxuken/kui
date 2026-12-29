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

## Timeline experiment

The [chat sample](../../addons/kit/samples/chat) sends a `kui/timeline` root
with a card template, room metadata and one page. The
[installed viewer component](../kui-cli/src/remote/document/timeline.lua)
binds literal fields, wraps text, tracks the viewport and reconciles
queued messages and reactions by operation ID. Both ends must support
this component. The document carries no script or bytecode.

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
