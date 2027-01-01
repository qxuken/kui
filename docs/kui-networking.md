# Kui networking · What should survive a broken connection?

[Implemented native watch preview](watch-protocol.md) · [Multiplexing measurements](../experiments/watch-mux/README.md)

**Design proposal for the prototype tree.** [Experiment notes](kui-networking-evidence.md) · [Review and decisions](kui-networking-review.md) · [Detailed composition rules](kui-composition.md)

An operator highlights errors in Harbor, groups them by minute, puts the chart beside a Folio incident note and shares a few rows with a teammate. The network drops. She can finish a sentence, scroll an approved copy and resize the chart. The live feed stops claiming to be current. A post awaiting confirmation stays pending. On reconnect the app must find out whether the post committed before offering a retry. Knowing it committed says nothing about who has read it.

**We have tested parts of this workflow separately.** The [loopback read prototype](../experiments/gui-pipes/NETWORK.md) now connects a trusted transform pipeline to independent native windows. It tests live selection, expiry and reconnection for occurrence tables and [a scalar file size](../experiments/pulse/README.md). If a file and a link serve the task just as well, keep them.

**Reading paths** · [Build a local tool](#build-the-local-version-today) · [Run a server-driven app](#keep-the-frame-local) · [Choose delivery rules](#decide-what-may-be-lost) · [Trace a watch](#how-a-network-watch-would-work) · [Recover a write](#how-an-uncertain-write-would-work)

**Recommendation.** Keep native interaction in the viewer, decisions in the owning app and connections in an optional workspace. Standardize the behavior of a connection before fixing its byte format. A local call, a worker and a remote server should be interchangeable only where they can keep the same promises.

## What runs today

Choose the smallest trial that covers your question. All of these assume trusted local code. Keep the experimental listeners on their intended loopback or private lab networks.

| Goal | Run | Transport and authority |
| --- | --- | --- |
| Try remote layout and native typing | [Preferences comparison](../crates/kui-cli/README.md#compare-document-and-quads) | Matching builds, plaintext loopback. The server sends quads or a document. The viewer owns the document controls. |
| Embed a local editor and work offline | [Folio](remote-client-witness.md) | A locally installed Lua or Rust Wasm worker, a separate sync grant and the app’s FOLIO/06 protocol. |
| Compose live read-only views | [Pulse](../experiments/pulse/README.md) and [watch dashboard](../experiments/watch-mux/README.md) | Opt-in macOS and Linux loopback preview. Choose a single watch or multiplexed TLS with optional client certificates. |
| Test enrollment, rotation and revocation | [Fleet recovery](../experiments/watch-fleet/RECOVERY.md) | Separate headless LAN lab. A pinned witness can detect a registry restore. A joint restore can go unnoticed by readers that missed intervening commits. |

The [watch protocol](watch-protocol.md) describes the current read implementation. The examples below explore a wider design. No general cross-app consent broker, public Internet listener or production identity service ships with these experiments.

## The idea to keep small

A view can expose the result of a user's choice as data. Another view can accept that result wherever it accepts an original source. A composed tool can therefore become one part of a larger tool.

```text
One offered window of occurrences
    ├── log viewer                         own scroll and selection
    └── chart → chosen rows → planner → chosen rows → inspector
                          └── approved copy → chat's own send operation
```

The arrows have different consequences. A live read can replace old rows. A copy discloses bytes that cannot be recalled. Sending a chat message changes somebody else's state. The viewer must never infer permission to do the third from permission to do the first.

**What already worked.** Independent authors built a herbarium capture source and a moment scrubber against a frozen occurrence format. The same planner that consumed Harbor logs accepted the new data. On the first specimen fixture, planning before scrubbing returned `D-11`. Reversing the order returned no rows. The planner could spend half the visible byte total. Looking only at the newest moment first left one known cost. Half of that could never pay for the only item. The two stages compose, and their order carries meaning. The new behavior came from the connection. Nobody added a specimen instruction to the viewer. [Trial and counterexample](../experiments/gui-pipes/DERIVED.md)

**Where the analogy to pipes stops.** Updates can supersede each other. Readers can pause independently. A result may be incomplete or confidential. A selection changes over time. A consumer must know which of these promises it is accepting.

### Build the local version today

From the repository root on macOS, try the [independent modules](../experiments/gui-pipes/DERIVED.md#try-it) with a release runner. These trusted Lua modules run with your local account access.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release -p kui-cli
python3 -B experiments/gui-pipes/run.py --producer experiments/gui-pipes/new-source/source.lua --via experiments/gui-pipes/holdout/panel.lua --via experiments/gui-pipes/new-sink/panel.lua
```

Pin the chart in Activity. Change Pack to 100%, choose Previous in the scrubber and inspect the IDs. Clear the chart to send a valid empty selection. Choose Follow 8 to restore live input. Now pause Pack. Its output stops while its input stays active. Resuming starts a new delivery session. A downstream reader cannot infer deletion from either case.

This is the entire [output hook](../experiments/gui-pipes/holdout/panel.lua) that lets the planner participate. The host restores the original values and order from the approved input. A [selector](../experiments/gui-pipes/PORTS.md) cannot invent rows by returning extra keys.

```lua
function C.select(s, cut)
  local keys = {}
  for i,index in ipairs(s.picks) do keys[i] = pipe.key(cut, cut.rows[index]) end
  return keys
end
```

## Keep the frame local

| Situation | Who runs application logic? | What survives a break? |
|---|---|---|
| Ordinary native app | Existing Kui app | Everything local. No network session, document conversion, workspace or database required. |
| Server-driven page | Server owns the model and actions. Viewer lays out installed controls. | Hover, focus, IME, selection, layout and scrolling over available data. A locally edited field can remain a draft. Server filtering and saving wait. |
| Local or embedded app | An installed worker owns its model. A parent can provide a viewport. | Its local activity can continue through page loss. Its own sync, storage and permissions have separate lifetimes. |
| User-composed workspace | Each app retains its model. A trusted host connects explicitly approved outputs. | Each connection has its own status. An approved copy can remain. Protected live views lock on loss. This row is proposed. |

A native view may be rebuilt or skipped. Start and close watches in lifecycle handlers. A visible frame must never be the event that sends an order. A tiny [counter](../examples/rust/tutorial/03_counter.rs) should still cost exactly what it costs today.

Here is the existing [Preferences field](../addons/kit/samples/preferences/view.lua), inside its toolbar.

```lua
kit.search({ key = "query", value = m.query, placeholder = "Search settings", label = "Search the settings", focus = m.focus_search,
  on_change = { kind = "query" } })
```

The [handler](../addons/kit/samples/preferences/main.lua) sets `m.query = msg.change.text`. In document mode the owner sends a control declaration, binding and opaque action ID. The viewer holds the edited value until the owner acknowledges its sequence. An earlier reply must not erase later typing. Losing the field can strand a draft. Tell the user and offer recovery where possible. No Lua source crosses the page connection. A locally supplied worker pack has a separate installation path.

**Try it on a trusted machine.** Run these from the repository root in separate terminals after `cargo build --locked --release -p kui-cli --target-dir target`. Use an unused loopback port. Keep the same runner build on both sides. The experimental page connection is unencrypted and unauthenticated. Anyone who can reach it can operate the app.

```sh
target/release/kui serve addons/kit/samples/preferences --mode document --listen 127.0.0.1:7878 -- --config "$PWD/target/networking-demo.toml"
```

```sh
target/release/kui connect 127.0.0.1:7878 --mode document --binary --latency 350 --jitter 35 --kbps 256 --offline 12000
```

Press Ctrl+4, type in Search and resize during the outage. Watch the difference between the field and the results. The file above is demo settings. [The three-placement launcher](remote-unified.md) also runs this app locally and embedded.

## Decide what may be lost

These are independent interfaces. Implement only what a particular app needs. None requires a common global state store.

| Need | Unit and owner | Rule on loss |
|---|---|---|
| Describe a screen | Document snapshot or patch, owned by the app | Patch only a known base. Otherwise request a full root and fresh action bindings. Keep eligible drafts by stable field identity. |
| See a current result | One bounded replacement per reader, owned by the producer | Skip superseded values. Reopen with a new authorized generation and a complete replacement of the requested window. |
| See every incident | Retained events with an application cursor | Resume from a verified position or report a gap. A chart of the current tail cannot promise alerts for every event. |
| Change authoritative state | One immutable intent and its decision, owned by the authority | Reconcile the same durable operation ID. An acknowledgement of a frame or a matching view proves no purchase. |
| Use a device or service | Scoped effect, owned by the local host or an app-specific adapter | Check current authority at execution. Discard stale replies. Already completed effects may need reconciliation. |

A million-message chat needs keyed pages and local virtualization. A collaborative editor needs edit bases and conflict rules. A video stream needs a media clock. A game can execute inside a local surface. Forcing all four into replacement windows would make the smallest app pay for the hardest case.

## The proposed read interface

An **offer** describes what can be read. A **watch** is one reader's temporary interest. A **grant** is the host's permission for that specific use. A **profile** defines what the offered data means. The existing local launcher only wires trusted modules together. It has no grant broker.

```text
describe(private source)                         → offer
project(installed adapter, input offer, choices) → offer
open(offer, approved grant, requested window)    → watch
watch.next(one credit)                           → replacement | status | end
watch.close()
```

Only the trusted workspace resolves offers and grants. A locator can be shared without conveying authority. Start with one input per projection. A subset can keep row identity. A transform that creates rows owns a new namespace. Its result carries the approved meaning, coverage and restrictions of its inputs. A saved recipe contains installed adapter identities, layout and non-sensitive choices. Reopening requires fresh resolution and approval. It cannot run an effect by itself.

**What the person approves.** Show the source account, named recipient, audience, fields, retention and expiry. Default a drag to the exact selected keys. Following a time range with late arrivals or following future changes to the selection requires separate approval. Provide the same preview, dismissal and branch-specific Stop with the keyboard. A reference carries a locator to resolve again. An export is irrevocable and may reach a whole sync audience. A managed cache remains subject to its grant. Check the exact bytes and audience again at release. Widening either requires a new decision. The user needs a way to see the active branches, the data's age and what a stopped branch used to feed.

The smallest useful connection is a **bounded, typed window**. In the [local experiment](../experiments/gui-pipes/CONTRACT.md), its rows are a subset of the last 32 occurrences. “Matches among the last 32” differs from “the last 32 matches.” An empty partial result cannot prove that no incident happened. An absent key may have fallen outside the window. Selection follows issuer, dataset, epoch and exact row ID. Position and display labels are insufficient.

### A composition that must fail

Two one-byte captures belong to the same specimen. Estimate storage on a filesystem using 4 KiB blocks.

| User's question | Computation | Answer |
|---|---|---:|
| One archive per specimen | Group captures, then round | 4,096 B |
| One archive per capture | Round each, then group | 8,192 B |

Both answers fit the same row and unit. Even the same key can identify the specimen. Pin **which object is counted, which rows were visible, how the value was derived and how unknowns are represented**. A profile is an agreed name and version for those rules. The application adapter interprets it. The networking layer checks agreement. No expression evaluator, adapter-name switch or label parsing belongs in the viewer.

Here is a proposed transport counterpart to the local selector. The following runs with Lua 5.4+ from `experiments/gui-pipes`. It uses an [executable design example](../experiments/gui-pipes/watch_model.lua), separate from the runner. A trusted local adapter has already checked the source and permissions.

```lua
local W = require("watch_model")
local profile = "tail32/group-by-accession/round-group-4096@1"
local w = W.reader(profile, "lab", "budget", "run", function() return 100 end)
local generation = w.begin()
assert(w.accept(generation, profile))
local permit = assert(w.credit(generation))
local cut = {
  contract="ops.example/occurrences@1", issuer="lab", dataset="budget",
  epoch="run", revision="7", coverage="partial", window="tail32", path="origin",
  rows={{id="A001", ms=2, label="Oak", category="size", bytes=4096}}
}
assert(w.replace(generation, permit, 1, profile, cut))
assert(w.view(generation).cut.rows[1].bytes == 4096)
w.close(generation)
assert(w.view(generation) == nil)
```

Run `lua watch_model_test.lua` for the counterexample. A reconnect with a changed profile fails even with compatible rows. A **false declaration still passes**. No type check establishes that the producer told the truth. The model checks local callbacks with a synthetic clock, trusted records and one reader. Its tickets are local objects. It sends no bytes, schedules no redraw and cannot erase previously borrowed values. Any onward offer must carry the profile and narrower coverage independently of the row data.

## How a network watch would work

[The loopback trial](../experiments/gui-pipes/NETWORK.md) now exercises this read path in a release runner. It combines Open with the first credit. [The follow-up](../experiments/gui-pipes/WATCH-PREVIEW.md) adds an independent TLS connection for withdrawal and separates the session from the payload codec. See [the review](../experiments/gui-pipes/NETWORK-REVIEW.md) for limitations.

Here is a proposed exchange after the user approves a source and recipient. Each letter stands for a distinct session, watch and generation tuple. The numbers are local to that tuple. Grants remain with their issuer.

```text
Viewer → source    Open A   profile=per-specimen-v1   scope=visible-tail
Source → viewer    Accept A
Viewer → source    Credit A ticket=7
Source → viewer    Waiting A                         ticket 7 remains usable
                   connection lost                  retire A, clear managed view
Viewer → source    Open B   same approved scope after a fresh check
Source → viewer    Accept B
Viewer → source    Credit B ticket=1
Late callback      Replace A ticket=7 ordinal=18     drop without touching B
Source → viewer    Replace B ticket=1 ordinal=1      validate, then show
```

The words above describe semantics. The example shortens the profile name. A real endpoint must pin the exact agreed identifier and version.

1. **Open.** Establish the principal and endpoint separately. Intersect supported contract versions with source policy, recipient, fields, purpose, scope and expiry. A local action creates a fresh attempt. Bind every message and queued callback to the session incarnation, watch and generation. A stale open reply has no authority.
2. **Ask for one value.** Reserve space before issuing a one-use ticket. Each reader owns independent credit. One slow reader gets no additional values. Keep at most one newer replacement waiting upstream. The read iterator can also wake for bounded control messages. Waiting consumes no ticket and cannot renew a lease. Withdrawal, close and end cancel the ticket, release its reservation and retire this binding even when no data credit is available.
3. **Replace atomically.** Check the tuple and ticket before changing credit. Validate the entire value, bound source, profile, scope and coverage before exposing it. A matching response spends the ticket even if its delivery ordinal is older and the data is discarded. Wrong tickets spend nothing. An invalid current result withdraws descendants.
4. **Disconnect.** Invalidate the old generation first, then cancel work. An approved local copy may remain labeled. Protected live data and its dependent views lock on observed loss, expiry, suspension or revocation. Recheck before paint, accessibility output, copy and action dispatch. A silent partition cannot give immediate remote revocation. Trial leases expire at most five seconds from the viewer's request on a sleep-inclusive clock. Use a fresh attempt on expiry in the first trial. This simplifies invalidation at the cost of more opens and possible flicker. A later renewal optimization must bind a fresh challenge to the original principal and grant. Reject renewals after expiry.
5. **Return.** Recheck the grant and profile. Start with a full window, even if the revision looks familiar. A changed source epoch requires rebinding. Never redirect old drafts or selection to recycled IDs. A late reply to the old watch cannot spend new credit, clear the current view or release a pending write.

**Which number matters?** Order deliveries by ordinal within the binding. This trial rejects a repeated current ordinal on new credit. An application revision is opaque. Send only changes, never reuse a revision for different data within one binding, and reject consecutive reuse. The model remembers only the latest revision. Deduplicate projected output by binding and output revision. Never use any of these numbers as an operation ID.

Use the [proposed bounds and admission rules](kui-composition.md) as test parameters. The broader trial allows up to 512 rows or 256 KiB decoded per watch, whichever binds first. The occurrence adapter keeps its stricter 32-row limit. Charge pending, pinned and derived data against a shared 16 MiB budget including a 1 MiB control reserve. Reduce requested scope explicitly or refuse admission. No silent truncation.

## How an uncertain write would work

Suppose a buyer confirms an order. The server commits, then the socket dies. The basket on screen cannot tell us whether another order would be a duplicate.

```text
Buyer   persist (scope, actor, operation ID, immutable intent, base, history point)
Buyer → authority   resume(cursor, lookup(ID) or submit(ID, frozen intent))
Authority           check identity, access and continuity
Lookup              return retained result, unseen, unknown or paused. Never execute
Submit              serialize continuity check, deduplication, effect and receipt
Duplicate           return original decision or reject conflicting intent or base
Buyer ← authority   current view + separately keyed receipt
Buyer               settle only the matching entry after required confirmation
```

This is a logical exchange. Chat, checkout and Folio already use different encodings. Reuse the [decision rule](remote-receipts.md), keeping conflict policy in each app. A retained receipt wins after continuity checks. If no receipt exists, a complete decision interval can establish that no decision had committed as of lookup. Retry the same intent under current permission only when safe. A gap means **outcome unknown**. Offer a status check and stop automatic retries. Stopping retries cannot undo a commit. A rollback signal pauses writes. Fence delayed originals before replacing an operation. No automatic replay of clicks.

Check permission to retain the content **before** journaling, even when the device is offline. A private draft does not confer a right to copy protected input into it. Refuse recoverable offline submission when storage is forbidden. Scope the outbox to its owning account. On restart lock entries for other accounts. If the audience changes while queued, suspend transmission and ask for renewed approval. Never rewrite an uncertain intent in place.

Chat can render a pending card and reactions. Folio can preserve conflicting text for review. Checkout can require independent publication before saying “confirmed.” A prefetched observation can be stale. External payment settlement needs its own evidence. A local Save or theme switch needs none of this machinery unless the application asks for it.

## Where to put the seams

- **Transport.** Start an authenticated pilot with TCP and TLS. Keep framing bounded and transport replaceable. Separate bulk transfers from interaction. Give each guest independent credit, cancellation, grants and connection lifetime. A page reconnect must not reset a healthy editor. Try MessagePack first for data records. Retain app-specific protocols. Defer a URL scheme, default public port and permanent binary ABI.
- **Viewer.** Keep keyed controls and small bindings native. Negotiate required features separately from executable versions and permission. Unknown optional presentation can fall back. Refuse an action whose meaning cannot be represented. Prefer local font roles and installed modules. Treat downloaded data, executable installation and access to external services as separate decisions. A signed publisher identity gives no device permission.
- **Effects.** “Choose a folder” can mean browse the server, choose on this device or upload selected contents. Name the side. Keep a local picker handle local. Upload needs a distinct approval tied to the destination and chosen content. Closing a page cancels its prompts. A stale callback cannot open a new prompt.
- **Placement.** Adjacent trusted transforms can share a Lua host. [Eight synthetic stages](../experiments/gui-pipes/SHARED.md) took the graph from ten processes to three. A stalled mapper then blocked every stage in the shared segment. Stateful interactive panels and independently supervised workers keep separate lifetimes. An embedded editor can sync on its own terms. Displaying a protected table beside Folio should give the editor no rows. Sending a copy into a syncing note is a separate disclosure to its audience. Existing local pipes give modules ordinary account access.

### Why leave some things out?

A drawing stream can preserve arbitrary pixels but it puts routine interaction behind a round trip. A full web runtime already has distribution and mature platform APIs. Recreating it would commit Kui to a compatibility surface that these experiments have barely explored. A replicated database can help one app reconcile changes but does not decide what a read-only guest should receive. Use those approaches when their properties matter. Keep arbitrary computation in the app's language. Add a shared rule only when different implementations can exercise it and removing it would force each caller to reimplement the same behavior.

## What would change the decision?

Repeat the loopback trial with a second implementation and freeze the meaning of each field first. Have another author supply a compatible producer and an intentionally incompatible one. Compare typed copy, a deep link and a direct app integration on the same task.

| Challenge | Fail the design if… |
|---|---|
| Swap sources and placement | A compatible source requires a pair-specific viewer edit, or estimates reach a measured-only reader. |
| Delay open, data and credit, then reconnect | Any retired callback changes the new view, approval, pending operation or capacity. |
| Stall one guest while a sibling submits an edit | The sibling cannot receive a decision or cancellation waits behind the stalled data stream. |
| Switch accounts or change the audience of a queued post | Another account sees the draft, or the new audience gets bytes without fresh approval. |
| Revoke across sleep and offline restore | A protected canary reaches the next frame, accessibility tree, clipboard or checkpoint after local invalidation. |
| Ask users to save, reroute and explain a result | They cannot distinguish a copy from a live disclosure, or simpler tools solve the task with less effort. |

Keep this in an optional workspace until the [full trial gates](kui-composition-trials.md) pass. The best current use case is a managed native tool with familiar controls and a few trusted data sources. There is no evidence here of a general advantage over a browser, an interoperable public network or a production sandbox.
