# Remote Kui after the two-writer experiment

**The server can own the application while the viewer owns the interaction.**
The most promising use is one installed native viewer for many remotely
managed tools. An app author can change a workflow on the host. Users
keep local typing, selection, scrolling and layout on a poor link. Both
sides must already understand the behavior of the controls involved.

This is a summary of the prototypes through `prototype/shared-collections`.
See the [later shop experiment](remote-priorities.md) for local presentation
changes, signed resource delivery and priorities. The earlier research notes
contain proposals that go beyond the running code.

## How the boundary moved

| Experiment | What we learned |
| --- | --- |
| [Quads and Preferences](../crates/kui-cli/README.md#compare-document-and-quads) | Streaming drawing commands preserves the server's rendering decisions. It also puts a round trip in the path of resize, hover, selection, typing and scroll. Useful as a reference and a possible fallback for custom drawing. |
| [Document and Preferences](../crates/kui-document/README.md) | Capture declarations before Kit expands components. Installed Core and Kit can lay out a new window size and edit locally. The host still computes search results, validates settings and owns callbacks. |
| [Harbor console](../addons/kit/samples/server-console/README.md) | A pending setting and its last applied value can be visible together. A manual scan is an online command. A live log needs small changes and a retention limit. |
| [Nightshift](../addons/kit/samples/chat/README.md) and [checklist](../addons/kit/samples/checklist/main.lua) | A template can render both provisional and confirmed rows. A form, a selected key, named fields and a few operations cover messages, reactions and tasks. A linked thread is another key. |
| [Two writers](remote-collections.md#two-writers-on-one-host) | A subscription answers what to show. A receipt answers what happened to an operation. They have different lifetimes and neither can replace the other. |

## What the viewer needs to know

The host sends data, layout, bindings and opaque action IDs. Lua application
code, bytecode, callback closures and process handles stay off the wire.
The native viewer has installed behavior, including a local collection
provider. The document types themselves are independent of Lua and graphics.

| Who decides? | Examples | On disconnect |
| --- | --- | --- |
| Viewer | Focus, hover, selection, layout, scroll, draft, selected source | Continue on locally available data. Keep drafts and scroll per key. |
| Viewer proposes, host decides | Add a row, replace text at a known revision, set a boolean | Show the pending change at its destination. Queue supported operations. Keep rejected text for review. |
| Host | New query results, uncached pages, committed state, server-side commands | Mark unavailable or stale. Avoid replaying raw input or arbitrary commands. |

The fixed collection vocabulary has no arithmetic, loops, arbitrary
predicates or action chains. The host supplies the item template and
computes labels and policy. The viewer can bind a field, select a key,
edit a row and produce a provisional result. A useful test for every new
primitive is whether a second unrelated app can use it unchanged.

## What must survive a reconnect

1. **The current selection.** Paint the cache immediately. Replace the
   active watch with the selected source, cached ranges, last installed
   clock and a new generation. A late reply cannot redirect navigation.
   The host can send changed rows or refresh just the relevant pages.
2. **The intended write.** Capture its source, row, values, expected
   revision where applicable and operation ID at submission. Switching
   views cannot retarget it. A frame acknowledgment only frees transport
   credit. It tells us nothing about the business outcome.
3. **The original decision.** Look up an uncertain operation before
   retrying. Return the decision and its revision alongside the current
   authorized row. If the host has forgotten a result, it may be impossible
   to tell whether the action happened.

In one native test Alice saved offline while Bob committed r1. Alice's
stale write was rejected. She reviewed both texts and saved r2. In another
Alice committed r1, lost her reply, and Bob then committed r2. Alice
recovered success at r1 while displaying Bob's r2. Replaying Alice's
assignment could overwrite Bob. Checking only the base revision could
incorrectly report a conflict. The receipt resolves both ambiguities.

## Evidence and limits

| Measurement | Result | Scope |
| --- | --- | --- |
| [Cold Preferences](remote-node-experiment.md) | 32,392 bytes for quads and resources, 2,307 for the document | One release run, Kit installed, 1040 × 760. No installation or connection setup cost. |
| [Steady Harbor log tick](../addons/kit/samples/server-console/README.md) | 440–455 bytes for changes versus about 3 KB for a populated view | The native viewer still reconstructs the document. |
| [Node, 200 synthetic rows](remote-node-experiment.md) | 0.357 ms local, 0.833 ms full document, 0.360 ms single-row edit | Forced headless layout with a change every frame. Experimental edit adapter. No network, GPU or app view generation. |
| [Warm selections](remote-collections.md) | 2,000 offline switches, zero requests, about 0.48 ms median Lua CPU time | Stubbed geometry and measurement. Online selection refreshes the subscription. |
| [Recovery probe](../examples/lua/tools/collection-probe.lua) | 128 changes to a row yielded one current row. At 129 the host refreshed the requested page and tail. | Synthetic archive with dense IDs and a bounded in-memory change log. |

The million-row archive is generated by ID. The viewer measures variable
heights locally and caches six pages of 64 rows per source. This tests
bounded rendering of a large logical history. It says little about database
throughput, memory across thousands of sources or arbitrary reordering.
The simulator exercises latency, jitter, bandwidth and socket cuts on
loopback. We have no public-network or browser performance comparison.

## Decisions still open

* **Identity and cache limits.** Separate record identity from position
  in a query. Preserve drafts through filtering, reorder, deletion and
  eviction. Set an overall byte budget. Show stale data, gaps, pending
  changes and conflicts where the user is working.
* **Durable outcomes.** The chat host keeps every receipt in memory for
  one process lifetime. An optional client outbox survives viewer restart
  against that same host. Persist decisions with mutations, bound their
  lifetime and define an unknown outcome. Whole-field conflicts still
  require human review. Collaborative text editing is a separate problem.
* **Fairness.** The shared demo allows eight peers on one runner. Credit
  limits frames. Test whether visible reads and small receipts can progress
  during long outbox drains, heavy transfers and a stalled reader. Keep
  records independent of transport while comparing scheduling approaches.
* **Compatibility and I/O.** Matching builds and a fixed vocabulary are
  current constraints. The [interface proposal](remote-interfaces.md)
  separates support for a feature from permission to use it. A folder
  browser on the host, a device picker and an upload are three distinct
  operations. Negotiate requirements when new screens introduce them.
* **Deployment.** Today the link is trusted loopback TCP. Demo names
  convey no verified identity. Before remote use, address transport
  protection, user and session authorization, resource grants, quotas
  and isolation. A browser viewer and a general Node producer remain open.

## The next two tests

1. **Filtered inbox.** Start a draft on B offline. Remove B from the
   result, put A in its slot, evict the page, then restore B. The draft
   must follow B. Reuse the same viewer for a task list with live sorting.
2. **Crash after commit.** Stop the host after saving a change but before
   replying. Restart it, let a second writer supersede the row, then
   recover the first outcome. Repeat after receipt expiry. Verify one
   commit per operation and an explicit unknown result when proof is gone.

These tests challenge the assumptions that make chat easy. They also
give us a practical stopping rule for the viewer vocabulary. If a screen
needs new application logic on the viewer, first consider a host decision
or an installed component with a narrow interface.

Further reading includes the research on [rendering and identity](remote-research-rendering.md),
[network scheduling](remote-research-network.md) and [optimistic synchronization](remote-research-sync.md).
