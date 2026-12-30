# When can a Kui view become somebody else's tool?

**Design draft 1 · proposed experiment · no compatibility promise.** [Retrospective](kui-retrospective.md) · [Review record](kui-composition-review.md)

> Our goal is to provide rich interactive ui. And we should have server driven and local experiences. But do give good foundation for really complex systems that we can't invision yet.

**Decision to test.** Keep Kui's native frame contract unchanged. Build one optional workspace app that lets a person connect read-only, bounded, typed outputs. A projection exposes the same kind of output it consumes. Prove that an independently built consumer can use a user's composition before standardizing a protocol. If ordinary channels, copy and links suffice, ship those and delete the experiment.

Imagine an operator selecting errors in Harbor, putting a live table beside a Folio incident note, brushing a time interval in a chart, then routing just that interval to an independently written shift planner. Tomorrow she reuses the chart and brush on delivery delays. No application knows another application's name. A successful test ends with an unanticipated consumer. Showing four windows together proves only placement.

## 1. Pay for what varies

| Module | Interface | Owner and exclusions |
| --- | --- | --- |
| Native app today | State → view, event → update | The app owns its state. Keep local focus, IME, selection, accessibility, scrolling and layout in the viewer. No broker on this path. |
| Optional document | Snapshot or patch at a known base, binding, invocation | A remote process or local worker owns app logic. Native controls retain interaction state. No general expressions, service credentials or downloaded code in declarations. |
| Optional read connection, proposed | Offer, open a bounded watch, replace a typed window, close | The workspace routes approved data between producers and consumers. Read access never creates an edit handle. |
| Optional effect or operation | Request scoped service, or submit a specific intent and reconcile its result | Apps define validation, prediction and durability. The runner mediates device effects and guest lifetimes. The read connection cannot place an order. |
| Optional surface | Mount, resize, focus, suspend, unmount | Host allocates space. A separately supervised app owns execution and may use a different sync protocol. A slot exposes no app data by default. |

An entirely local [counter](../examples/rust/tutorial/03_counter.rs) keeps one integer and three messages. A view can run twice or be skipped under the existing [App contract](../crates/kui-native/src/app.rs). Start I/O in lifecycle handlers. Wake on new data. Never subscribe, prompt or perform a purchase during layout. Require no new dependency, processes, allocations for routing, identifiers, serialization or registration in this build. A local table can already pass an immutable [Channel](../crates/kui-channel/src/lib.rs) to a filter and return another via `take`. Hold the revision itself to pin it. Resolving a handle can yield the latest revision. Never interpret an imported map as a local handle.

A native or remote application remains free to implement its own data abstractions. The experiment must earn a place outside Core. Place it alongside the CLI. Adapt channels at the local end and the [document viewer](../crates/kui-cli/src/remote/document/viewer.rs) at the UI end. No common process, mandatory database, global type registry, new application language or new URL scheme is required.

## 2. The smallest wager

Assume one human, one foreground workspace and explicitly enrolled producers. The workspace and its fixed local renderers are trusted. Inputs are fallible. Remote endpoints must already have an authenticated adapter. Only loopback fixtures until that assumption is met. Unrestricted recipient processes can keep or forward everything delivered to them. A malicious OS, colluding processes, screen capture and covert channels are outside the guarantee.

Here is the whole proposed *read* interface, in notation, independent of transport.

```text
describe(private binding) -> Offer(contract, modes, bounds, scope preview)
open(offer, local grant, demand) -> Watch
Watch.next(credit) -> Replace(generation, revision, coverage, rows)
                    | Status(reason) | End(reason)
Watch.close()
project(installed adapter, input offers, fixed parameters) -> Offer
```

An offer is a potential source. A watch is one consumer's actual interest. The grant is a broker-owned handle, never resolved by interpreting application data. Describe only after source-side discovery permission. Open rechecks current source authorization, contract and the intended recipient. A reference can identify a source across sessions but cannot open it alone. No graph-wide mutable observable store. Start with a single input per adapter. A scalar can use one keyed record. No graph joins, arbitrary predicates, remote transforms, command connections or lossless subscriptions in v0.

**Contract example.** An illustrative publisher-scoped `ops.example/occurrences@1` declares opaque stable occurrence IDs scoped to issuer, dataset and epoch, `occurred_ms` as signed UTC Unix milliseconds, and a bounded UTF-8 label. Optional severity uses a documented enum. Order by time then ID. Required fields cannot be absent or null. A replacement carries a finite set, a tail of N or an explicit range, with complete or partial coverage relative to the request. A chart can count visible rows. It must not call that a global failure rate. Distinguish instant, duration, count and currency. No silent unit conversion. Ignore unknown optional fields only if they do not change meaning. Reject unknown required semantics, wrong types, duplicate IDs, limits and incompatible major versions before publishing anything. Offer a separately negotiated plain export if allowed. A compatible shape does not prove a trustworthy interpretation.

**Selection is a relationship.** Store selection as a set of keys scoped to the input, independent of rank, focus and scroll anchor. Capture exact selected keys and revision when dragging. “These 12 rows” remains fixed across sorting. “Current errors in this workspace” includes future rows and needs separate source support and approval. A filtered-out row may remain selected but is visibly hidden and excluded from an export until reaffirmed. Eviction means unknown. Deletion becomes explicit only with authoritative evidence. A new epoch stops old references and drafts from targeting recycled IDs.

**Wire if needed.** Use one length-bounded, data-only MessagePack profile over an existing authenticated transport for the trial. Negotiate contract and support separately from permission and binary version. Conceptual records are Open, Credit, Replace, Status, Close. Session-scoped watch IDs route responses. Bind source, epoch, requested window, permitted fields and generation at open. Changing any creates a fresh generation. Transport credit only acknowledges capacity. A full replacement requires no earlier patch. Document patch bases, native action IDs, operation IDs, grants and row keys stay in distinct namespaces. A local adapter has the same observable behavior without a codec. Do not freeze the byte format before two independent adapters pass.

## 3. What closes under composition

A trusted chart adapter exposes its brushed subset as an offer of the original contract. A consumer can use it wherever the narrower scope and completeness suffice. An aggregate may expose a different contract with its own units, IDs and version. Preserve protected lineage through every projection. A saved graph has named input sockets and selected output offers. Reopen under new local grants and plug the graph into another graph. The output cannot grant access beyond any ancestor. The graph contains connections and fixed parameters to installed code. Application code computes results. The workspace has no evaluator for user expressions.

```text
Harbor.errors ──┬── native log (selection A)
                ├── trusted table beside Folio (selection B)
                └── time chart → brushed occurrences → shift planner
                                      └──────────────→ approved snapshot to chat
```

**Example trace.** Alice chooses current errors on host H. The workspace shows the allowed fields and future-row scope. Generation 4 receives revision 17 with keys e7 and e9. Brushing selects e9 and publishes output revision 1. A new sort reopens the upstream watch at generation 5. A late replacement from generation 4 is dropped. The chart rechecks membership and marks missing rows unavailable. The note stays editable. The chat copy previews exactly what will leave. Sending remains a separate action in chat. Closing the chart invalidates its interactive output until a fresh instance is attached.

The workspace expands nested recipes before opening anything. Reject cycles, recursive recipes and budget overflow. A deliberate user gesture may initiate an independent action with a preview. No automatic write-back or action chaining. An externally triggered loop still needs rate limits. No atomic snapshot across independent sources. One slow table must not freeze another. A graph can expose several outputs, each with its own revision. Dependencies and shared cuts must be visible to the user.

## 4. Authority is part of the user interaction

| Choice in trusted UI | What crosses | What persists and how it ends |
| --- | --- | --- |
| Copy once | Reviewed, bounded bytes at one revision | Irrevocable disclosure to the named recipient including its sync audience. Deleting the original cannot recall it. |
| Send reference | Approved locator and minimal label, optionally pinned | Requires fresh resolution on use. A pinned revision may be gone. A moving reference must say so. |
| Watch live | Approved fields and key or query scope for a named recipient | A session grant with a deadline. Stop future delivery on close, expiry or observed revocation. Delivery to an unrestricted app is ongoing export. |
| Show beside or embed | A viewer-owned, independently labeled placement | No raw values to the enclosing app. In v0 use a separate trusted pane. Decline an inline placement if isolation cannot be established. |

A read-only grant to a syncing Folio worker could leak incident logs to coworkers. For display only, the workspace must own the pixels, focus, selection and accessibility subtree. Keep text, input, clipboard content and data-dependent size callbacks out of the note. An unrestricted external chart needs an explicit export. Deny forwarding by default. Each additional recipient or widening scope requires its own approval. An installed transform that sees private rows belongs to the trusted computing base. Unknown plugins receive nothing. Restrict metadata too, including counts, labels, endpoint names, query filters and error strings.

The trusted chooser names producer, account, recipient, audience, fields, fixed vs evolving rows, reason, expiry, storage and onward disclosure. Offer a keyboard equivalent to dragging, cancellation, accessible preview and a persistent source indicator. An inspector follows a displayed row back to its source and transformations, shows age, scope, skipped updates, active readers and dependent outputs, and lets the user pause or revoke one branch. No data or secrets in diagnostics by default.

**Revoke.** Invalidate the affected generation and descendants before touching queues. Recheck at delivery and before paint. Cancel reads, clear managed buffers and derived views, release focus predictably and announce the new status. Old replies cannot revive the branch. Prior exports and effects already in flight remain outside recall. A remote revocation can be delayed by a partition. Deny offline access to protected live data. Lock on link loss or expiry, whichever is observed first. Offline reopening restores only approved local copies, local drafts in the owning app and labeled placeholders for unavailable sources.

**Save and restore.** Save private layout, pinned adapter identities, port names, contract requirements and non-sensitive preferences. Keep binding details private per account. Never serialize grants, process handles, raw records, tokens or callback IDs into a recipe. Revalidate every edge on reopen. Missing adapters, blocked upgrades, revoked access or deleted resources leave a recoverable hole. A shared template strips bindings and private parameters. Do not let a template initiate network or device effects. A duplicated dashboard instance gets fresh identities and independent cancellation.

## 5. Runtime rules and non-goals

**Pressure.** Trial bounds per watch are one outstanding credit, a 256 KiB decoded window of at most 512 rows and one latest pending replacement. Use a 16 MiB aggregate data budget and 32 live watches per workspace. Reject oversize records. Request smaller windows explicitly, never silently truncate. Coalesce superseded state, report skipped revisions, drain fairly across consumers, and reserve progress for cancellation. Each connection holds independent demand. Cancel upstream on the last release. Charge cached and derived copies too. A stuck source or worker times out to a labeled placeholder. Keep the last good revision only while permitted. Do not stall native input waiting for it.

**Delivery.** Revision order is per generation. Ignore older replies, reject conflicting equal revisions. Reconnect with a fresh authorized generation and full replacement. A lost revision can hide a brief outage. “Notify me about every failure” needs a replayable event log with an independent cursor, retention, deduplication and an explicit gap after expiry. Keep that app-owned. A persistent reordering, lossless high-rate media or a million visible rows would be counterexamples to full replacement. Virtualize locally and ask for bounded windows. Video, audio and games keep their own clocks and specialized surfaces.

**Writes.** A local button can just update local state. A bound field can keep a pending draft. For recoverable intents, freeze the target, base and operation identity at submission. Render allowed overlays over authorized state. The application defines prediction, conflict resolution and the point of success. Keep rejected text for review. Reconcile uncertain decisions before any retry. A stale history, expired evidence or missing permission may force a hold. A watch receipt cannot prove a purchase. Do not replay raw clicks on reconnect. Witness prefetch remains a separate, deliberately weaker policy. A server folder browser, local picker and upload require distinct effects. A remote path can never act as a local file grant.

**Supervision.** A remote page, a mounted editor and the editor's sync connection can fail separately. Keep a placement alive only for the same authorized instance. Fence worker replies by incarnation. Release children on removal, stop or revocation. A dead worker may restore the last completed checkpoint. Never infer that an external action stopped with it. Use a replaceable transport, bound input and service work, and keep bulk transfers away from interactive updates. No production sandbox or compatibility claim.

## 6. Alternatives and deletion tests

* **Host-only composition.** Existing [components and slots](../examples/rust/tutorial/11_extensions.rs), channels, file exports, deep links and dashboard-specific connectors may meet the actual need. They are the control. A custom dashboard already gets fan-out without pairwise integrations. An independent consumer of a user's saved output is the extra bet.
* **Document as the interchange.** A screen omits units, provenance, hidden rows and intent semantics. A chart scraping visible text breaks under localization. Keep UI portable separately.
* **Universal reactive graph.** Spreadsheet references suggest explicit dependencies, CSS suggests local constraints and redstone suggests rich behavior from simple rules. Automatic evaluation cycles, side effects, scheduling and debugging become a new language. Keep composition acyclic and computations installed.
* **Pure pipes or actors.** Unix pipelines suggest feeding outputs back as inputs. A slow reader, a human-selected range and a revocable audience break the simple stream metaphor. Erlang-style supervision can restart a producer without making a payment safe to retry. MIDI suggests small profiles, with the same risk of mutually unintelligible extensions. Git objects and refs suggest separating pinned and moving names. Neither conveys permission. HTML forms, HyperCard and Figma suggest links, actions and nested instances. Visual reuse alone says little about data reuse.
* **Remove a primitive.** Without offers, compare copy and reopen. Without stable keys, reorder under selection. Without replacement, try a transient update and a slow sibling. Without projection outputs, try reusing a brush. Without separate grants, hand a protected table to a syncing editor. Remove durable operations, subscriptions, effects and surfaces from the counter. Success there is required. Multiple uses are evidence of leverage, though a single revocation or accessibility mechanism can be justified by one serious failure.

## 7. Experiments that can reject this design

All gates below are proposed, unmeasured and negotiable **before** trials. Compare identical workloads on the same release build and machine. Retain seeds, traces, version pins, failures and negative controls. Measure cold and warm, disconnected and restored, at zero added delay and the existing 350 ± 35 ms, 256 kbps profile.

| Trial | Build and compare | Stop or change course when |
| --- | --- | --- |
| A · One feed, three consumers | Generate a million logical log rows and a burst of short-lived failures. Virtualize the log, brush a chart and drive independent notifications. Stall one reader for 30 s, change filters, cut and resume. Compare a direct channel and a durable event reader. | Lost selection on reordering, silent gaps, incorrect totals or an unaffected reader stalling reject the contract. If every-event delivery is required, show the state-only failure and use the separate reader. |
| B · Unknown destination | Freeze two producers, two consumers and a filter. Have separate teams add a third of each endpoint. Require all nine compatible pairings through the filter. Save one brush as a reusable offer. Compare typed copy, reference, live and trusted pane against file export and connectors. Change units and revoke amid queued work. | Any per-pair code, silent meaning change, leaked canary or unusable keyboard path blocks promotion. If copy and links perform as well for repeated use, remove live sharing. |
| C · Personal workspace | Compose Harbor, chat, Folio and shop. Duplicate, nest, revoke, swap account, hang the editor, restart offline and restore with a missing package. Compare separate windows. | Revived authority, unexpected effects, inaccessible focus, lost local drafts, blocked siblings or a false success veto the feature. A locked protected pane is expected. |
| D · Substitute sources | Use one read-only occurrence table with memory, SQLite, weekend-db, remote host and local Wasm. Freeze the consuming document. Record adapter lines, negotiated losses, identity, a11y tree and resource cost. Repeat with a write and require explicit unsupported semantics. Run the unchanged counter too. | Any consumer edit for the shared semantics, new counter dependency or implicit widening rejects the seam. Record differences in consistency and durability separately. |

Before adopting, require the same role/name/value and keyboard task outcomes, no new mandatory counter work, no unauthorized bytes in seeded sinks, bounded memory after 100 open/close cycles and no more than 2 ms additional p95 local CPU input-to-frame time at 60 Hz. Measure actual presentation separately. Start with B using local fixtures and one opt-in workspace. If it fails, retain the local library, document adapters and explicit exports. Do not build a platform to justify the protocol.
