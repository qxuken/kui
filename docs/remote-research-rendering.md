# What should survive a streamed update?

**Keep selection and unsaved edits outside the rendered rows.** A viewer can
forget a page and still know which record the user chose. Kui’s
[collection prototype](../crates/kui-document/README.md#collection-experiment)
already separates a reusable item template from six cached pages. Dense,
append-only IDs let position double as identity. A filtered list is a good
way to test what happens when those diverge.

## Lessons from earlier systems

| Precedent | What to borrow for Kui |
| --- | --- |
| Mark Roseman’s [Proxy Tk paper](https://www.usenix.org/legacy/events/tcl2k/full_papers/roseman/roseman_html/) (2000) describes local text editing and a button that flushes sibling values before reporting a press. | Capture the target row and declared input values together at Save. A queued operation must still refer to that row after the user changes selection. |
| [Airbnb’s Ghost Platform](https://medium.com/airbnb-engineering/a-deep-dive-into-airbnbs-server-driven-ui-system-842244c5f5) uses a shared schema for native sections, layouts and actions. The [React Server Components RFC](https://github.com/reactjs/rfcs/blob/main/text/0188-server-components.md) describes streaming UI in pieces and merging new properties into existing client components. | Send the layout and editor first. Fill the items slot as pages arrive. Keep behavior in installed viewer components. A new interaction then costs a viewer change, while rearranging existing controls costs only a document change. |
| [LiveView streams](https://hexdocs.pm/phoenix_live_view/Phoenix.LiveView.html#stream/4) identify items, prune either end and reset a list. Its [input synchronization guide](https://hexdocs.pm/phoenix_live_view/syncing-changes.html) explains why earlier replies can roll back newer typing. | Treat pruning as cache eviction. Continue overlaying pending edits on fresh data. A page refresh alone cannot acknowledge a write. |
| Android’s [RemoteViews.addStableView](https://developer.android.com/reference/android/widget/RemoteViews#addStableView(int,%20android.widget.RemoteViews,%20int)) can recycle a compatible view with old properties still set. | Rebuild presentation from the current template and row. Preserve only explicitly owned local state. Invalidate measurements on template changes. |
| [React Spectrum selection](https://react-spectrum.adobe.com/v3/selection.html) can hold keys before rows load. Its “all” includes unloaded rows. | Start with one optional selected key. Defer “all matching” until the host can identify the query and define what happens when its membership changes. |

## Smallest change worth testing

Within one host session and collection, give the viewer a selected row ID
and drafts indexed by row ID and field. A detail editor reads the selected
row through the existing literal bindings. If its page is missing offline,
show the retained draft and mark uncached fields unavailable. Bound draft
storage separately and surface a full store before accepting another edit.
Reuse the [outbox](../crates/kui-cli/src/remote/document/collection.lua)
and extend the boolean setter to declared text fields. Retire only the
matching submitted version on receipt. Leave conflicting writes for host
review. This proposal needs no general expression evaluator.

## Experiment to distinguish position from identity

Replay the same trace with state attached to visible slots and with state
keyed by record. Select B, edit its title offline, switch to A, then reconnect
to the same session. Have a fixture return a filtered page with A in B’s old
slot. Visit enough pages to evict B, restore the filter, reopen B, save and
type again before the receipt arrives.

Require zero edits shown on A, B’s draft restored after eviction, exactly
one save targeting B and no rollback of the later typing. Record retained
bytes as clean pages cycle. Growth proportional to pages visited would
mean the viewer is keeping more than the selected key and dirty fields.
