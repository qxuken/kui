# Remote Kui with local interaction and two-sided I/O

The [native comparison](../crates/kui-cli/README.md#compare-document-and-quads) implements two loopback prototypes. Quads uses `KUI-RM02`. Each frame echoes the resize serial, so returning to a previous window size cannot reopen input on an old frame. Key messages carry physical key and location names alongside the logical key. Use matching builds. `KUI-RM01` used a different positional record and is rejected during setup. The server compares the ordered hit keys, shapes, rectangles, clips, transforms and scrollbar geometry before accepting a press. That guard can miss changes to item meaning or handlers at identical geometry. Treat it as a demo safeguard. The viewer reserves F1–F4 and Ctrl+1–4. A cut releases held keys and captured non-primary buttons, clears hover and cancels the primary gesture without a click or drag end. Document mode uses `KUI-DOC1`, data-only snapshots, optional deltas and local bindings. The [Harbor prototype](../addons/kit/samples/server-console) browses temporary files through host actions. The broader service contracts, interface negotiation, authentication and filesystem operations below remain proposals. See the [document implementation notes](../crates/kui-document/README.md) for the current boundary.

## Where to split

**Let the app describe what can be done. Let the machine that owns a resource decide how to do it.** The viewer runs Core and trusted UI extensions, performs layout and handles gestures. The server runs application Lua, validates operations and owns committed app state. Either side can offer a narrow service to the other. The side that opened the socket has no special rights over the other machine.

For Lua, capture declarations between [the app's view returning a table](../crates/kui-lua/src/lib.rs#L989) and [component placement](../crates/kui-lua/src/lib.rs#L3098). Encode known nodes, properties, child groups and event bindings as data. Replace callback payloads with opaque action references. Keep Lua handlers on the app host. Use the same document model for other producers. Lua tables with functions, process handles or arbitrary metatables are outside this format.

In a local release experiment, a second runner loaded a data-only snapshot of Preferences without its app code. General and search rendered byte-identical PNGs to the original at 840×560, 1040×760 and 1320×890. A small draft binding supported typing and selection. Core retained a scroll offset and handled hover. Filtering stayed on the app side. This tested local replay, not live patching or arbitrary apps.

## Four pieces to compose

| Piece | Contract | Examples |
| --- | --- | --- |
| Interface | A versioned name, typed inputs and outputs, obligations and lifetime. Either peer may provide it. | A chart with child slots, a directory service, a file picker |
| State | One writer per revisioned value. A document is a set of keyed placements with values, named children and action bindings. | A list page, a draft, a result set, a view |
| Operation | Call an offered action with typed arguments. Identify this call separately from the action. Allow progress, cancellation and a terminal result. | Pick a folder, save settings, submit a query |
| Resource reference | An owner-issued, scoped reference with permitted operations and a lifetime. The owner validates every use. | A directory, a read-only byte source, a trace at revision 12 |

A component has a local implementation that turns state into UI and gestures into operations. A service has an implementation that carries out operations. A declared interface describes semantics. Discovery establishes availability. A **grant** determines which uses the owner allows in this session. Keep all three distinct. A viewer can implement file picking while denying it to this app.

There are useful precedents in [Wayland's interface versions](https://wayland.freedesktop.org/docs/html/ch04.html) and [Cap’n Proto's ability to pass interface references](https://capnproto.org/rpc.html). Kui can adopt the ideas independently of their encodings. Start with two peers and no forwarding of authority to third parties.

## Pressing Choose in Preferences

[Sync folder](../addons/kit/samples/preferences/view.lua#L67) declares `browse = "folder"`. [Kit](../addons/kit/src/inputs.tl#L314) calls `request_files`, then [treats a selected path as a text change](../addons/kit/src/inputs.tl#L1071). The [headless runner](../crates/kui-native/src/headless.rs#L753) immediately returns an empty selection, which [Core defines as cancellation](../crates/kui-core/src/dialog.rs#L1). Moving Kit into the viewer could cause the opposite bug. A successful native pick would send a device path to an app that [expands the server's HOME and checks its filesystem](../addons/kit/samples/preferences/settings.lua#L72) before [saving server settings](../addons/kit/samples/preferences/main.lua#L78).

| User intent | UI on the viewer | Owner and result |
| --- | --- | --- |
| Configure the existing sample | **Choose on server…** opens a Kit folder browser with a labeled workspace and breadcrumbs | Server lists permitted children, resolves the selected directory to its own path and updates its draft. No file bytes cross. |
| Configure a real device sync agent | **Choose on this device…** opens the local system picker | The device keeps the directory grant and device setting. Share a display label only if appropriate. A persistent sync agent needs a separate lifecycle. |
| Import local data | **Upload to workspace…** opens a local picker and shows the source, destination and scope | A separate transfer copies approved bytes. On completion the server returns a new server-owned reference. |
| Export a server report | **Save a copy on this device…** opens a local save dialog | Server offers a bounded read. Viewer writes through its local grant and reports completion without disclosing the path. |

For the existing sample, replace the implicit native browse prop with a text field plus a server browse action. Preserve manual entry for a directory that does not exist yet. Validate both browsed and typed targets under the same app policy at use time. If listing is unavailable, say so and allow valid manual entry. A remote field with ambiguous ownership must not silently invoke a local OS dialog.

For a device operation, declare the binding before the gesture. The viewer checks its policy and initiates a local picker directly from the click. This also accommodates the [browser picker activation requirement](https://wicg.github.io/file-system-access/#api-showdirectorypicker). An unsolicited request can display a prompt for a new user gesture. A server message alone cannot authorize device access. [XDG portal requests](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Request.html) illustrate a separately cancellable interaction.

A pick returns selected, cancelled, denied, unavailable or failed. Key the reply to the request and the field's lifetime. Ignore a late selection after Revert, unmount or a new pick, and release any unused grant. A display path alone never conveys authority. Uploads require independent consent, quotas, cancellation and a receiver-confirmed offset for resumption. [tus](https://tus.io/protocols/resumable-upload#core-protocol) has a useful offset model.

## How an unfamiliar extension works

Core already has [extension providers](../crates/kui-core/src/runtime.rs#L2725), [named groups and components](adr/0060-components-an-extension-provides.md), and [contribution slots](adr/0067-slots-fold-into-components.md). [Kit is one built-in provider](../crates/kui-runner/src/kit.rs). Generate data-only interface descriptions alongside the wrappers from [kui-addon-schema](../crates/kui-addon-schema/src/lib.rs#L36). Add contract revisions, default values, behavior, required features, resource ownership and typed channel columns. Give untyped extensions an explicit adapter. Keep local implementation IDs, native ABIs and executable schema files off the wire.

A release probe walked the unexpanded Preferences trees in General, Sync, Network, Notifications, Advanced, a search for `sync` and the reset dialog. It compared component names and top-level prop names with [Kit's schema](../addons/kit/schema.lua), allowing `key` and `fresh`. All observed names matched. General used 11 of 52 Kit components. The seven states used 16 in total, plus rows, columns, text and menu bars. This checked names only. **General and Sync both use text fields, but Sync introduces the folder operation.** Checking component names once on connect would miss it.

### Binding rules

1. Select a common protocol version for framing and basic records. Each peer advertises relevant supported interfaces, revision ranges, limits and feature flags within its policy. Avoid sending an inventory of unrelated installed software.
2. Agree on a revision for every required interface in the next document, including nested requirements and event payloads in the reverse direction. If a viewer offers picker 1.1–1.3 and the app can produce 1.2–1.5, select 1.3. Both must actually implement 1.3. Package versions and schema hashes help diagnostics.
3. Bind the agreement to compact IDs for this attachment. Resolve newly introduced requirements before applying a patch. Stage and validate the whole revision before swapping it into the window. A changed binding needs a fresh ID. On reconnect negotiate again.
4. A minor addition needs defined behavior when absent. Changed units, meaning, required fields or event guarantees need an adapter or new major. A new mandatory safety constraint cannot be ignored as an optional style field. Reject unknown required semantics before enabling an action.

Try a trusted installed implementation first. Otherwise let the server expand the component into supported declarations, or offer an explicitly equivalent alternative. An optional decoration may disappear. Disable an unavailable action with a reason, or reject a required screen with a precise diagnostic. Preserve the last valid view for inspection and invalidate obsolete actions. Never auto-run a peer's plugin. A novel local gesture requires local code. The existing quad stream could support an explicitly remote drawing region, with its latency and offline limitations visible.

**Example beyond Kit.** A trace extension offers a span picker. A capable viewer presents an interactive timeline. A basic viewer gets a paged list of names and durations. Both emit `select(span_id)`. [Kit's waterfall](../addons/kit/schema.lua#L688) emits a row, so translate the row through the exact displayed dataset revision. A delayed event after sorting must still select the same span or be rejected. If time-range selection is required, add equivalent controls or report the missing behavior. [Local channels](adr/0065-a-data-channel.md) resolve inside a process. Materialize authorized pages by dataset reference and revision on the viewer, then build a local channel.

## Transport, identity and reconnection

Use a small Kui protocol over a bidirectional connection. Keep application records independent of HTTP. Start native with bounded, length-prefixed binary records over TCP. Use a maintained TLS 1.3 library before connecting across machines. A future browser adapter can carry the same records in [binary WebSocket messages over TLS](https://www.rfc-editor.org/rfc/rfc6455.html#section-5.6). A WebSocket opening handshake uses HTTP. Operations inside the connection can originate at either end.

One TLS 1.3 handshake establishes protection in both directions with [distinct client and server traffic secrets](https://www.rfc-editor.org/rfc/rfc8446.html#section-7.1). Verify the server's certificate and [expected identity](https://www.rfc-editor.org/rfc/rfc9525.html#section-6). [Client authentication during TLS is optional](https://www.rfc-editor.org/rfc/rfc8446.html#section-1). Use mutual TLS when device certificates are appropriate. Independently establish the user and authorize access to the app. A TLS-terminating proxy sees plaintext. Choose that trust boundary explicitly. Disable [replayable early data](https://www.rfc-editor.org/rfc/rfc8446.html#section-8) for Kui.

Keep one connection driver responsible for protected I/O. The current [pair of cloned TCP handles](../crates/kui-cli/src/remote/server.rs#L33) is specific to the experiment. Use bounded queues and reserve capacity for control, cancellation and small UI changes. Chunk and pace bulk bytes under separate credit. Separate queues cannot remove TCP head-of-line blocking. If transfer tests show UI stalls from loss, evaluate [independent QUIC streams](https://www.rfc-editor.org/rfc/rfc9000.html#section-2) with the same records.

### Example exchange

Illustrative names only. The viewer and server can both initiate calls. The directory in this exchange belongs to the server.

```text
Viewer                                                App host
        <──── protected transport and authentication ────>
Offer(document versions, viewer interfaces, limits) ────>
        <──── Select(version, host interfaces, limits)
Attach(app, authorization, prior session if any) ───────>
        <──── Attached(session S, generation 8)
        <──── Bind(interfaces) + Snapshot(revision 41)
Applied(41) ───────────────────────────────────────────>
Call(21, browse action, allowed root R) ───────────────>
        <──── Result(21, page of names and child references)
Call(22, choose action, child C, field revision 4) ────>
        <──── Result(22, accepted) + Patch(41 → 42)
```

Separate the lifetimes of a connection, an app session, a document revision, a draft and an operation. A session ID is a locator. Only authenticated and authorized attachment confers control. A [resumed TLS connection](https://www.rfc-editor.org/rfc/rfc8446.html#section-2.2) still requires an app attach decision.

- **While connected**, keep local drafts over the latest server values. Identify a draft by session, stable field identity, incarnation and base revision. Echo the latest accepted edit sequence. An old response cannot replace newer typing. Respect IME composition. Coalesce only bindings explicitly declared safe for latest-value delivery.
- **During an outage**, keep hover, selection, resize, scrolling through cached content and permitted drafts. Label stale results. Cancel remote captures and pending remote prompts. Continue purely local activity where authorized. Disable Save and uncached browsing. Never replay clicks, dialogs or submissions.
- **On reattachment**, reauthenticate as needed, authorize the same user and app, atomically fence the old controller, renew grants and rebind interfaces. Install a fresh compatible snapshot. Restore drafts only against matching fields and bases. On conflict offer both versions. Report expiry or a new session explicitly.
- **When a reply is lost**, distinguish a presented view from a committed operation. Ask about a pending Save by its stable operation ID. If the app cannot prove its outcome, show it as unknown and refresh. Only retry with an explicit deduplication contract. See [recovery in the drawing proposal](remote-rendering.md#disconnects-and-recovery).

## First experiments to build

1. Keep the current quad mode for comparison. Try a separate tree mode with a fixed set of safe primitives, installed providers, whole snapshots, stable bindings and local drafts. Measure input-to-presentation during an outage and while transferring a large asset.
2. Implement the server folder browser with ordinary Kit controls, then a device-only pick and an explicit upload. Put identically named directories with different contents on the two sides. Verify no unintended bytes or machine-local paths cross. Revert during a pick.
3. Exercise different runner builds, a missing optional component, a late requirement on the Sync page and an incompatible event revision. Test a non-Kit provider with a fallback. Reconnect to a different provider set while editing and reorder data during selection.
4. Drop the connection immediately after Save. Confirm the user can distinguish pending, committed and unknown results. Keep the experiment on trusted loopback until transport authentication, app session authorization and I/O policy are in place.
