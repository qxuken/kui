# Editing cached rows while the host owns the data

**Keep an authoritative view and a separate queue of edits.** The viewer can draw a checkmark immediately. Only the host can say whether the task is complete. The [collection experiment](../crates/kui-document/README.md#collection-experiment) already handles provisional rows, boolean assignments and receipts. The next question is what survives a lost reply when another writer changes the same row.

Immediate feedback and offline work are two goals of [Kleppmann et al., *Local-First Software*](https://martin.kleppmann.com/papers/local-first.pdf#page=2). A bounded cache still depends on the host for uncached data, validation and long-term access. Describe the capability as offline editing of cached rows.

## What to borrow

| Precedent | Implication for Kui |
| --- | --- |
| [Electric Shapes](https://electric.ax/docs/sync/guides/shapes) select subsets of rows and columns. Its [write guide](https://electric.ax/docs/sync/guides/writes) leaves mutations to the application. | Let the host publish a view model with display fields, editable fields and stable row keys. Keep filtering, ordering, permissions and derived labels on the host. Missing from a page can mean filtered out or evicted. Only an explicit host result establishes deletion. |
| [Figma’s multiplayer design](https://www.figma.com/blog/how-figmas-multiplayer-technology-works/) reapplies offline edits to a fresh document and resolves conflicts per property in server order. Concurrent replacements of one string can lose text. | Overlay only the edited field. A pending checkmark should leave a new owner visible. Preserve both versions of a disputed title for review. Whole-field assignments cannot provide collaborative text editing. |
| [Replicache](https://doc.replicache.dev/concepts/how-it-works) applies an authoritative patch, reruns outstanding mutations and publishes the resulting view atomically. [Confirmation and data must agree](https://doc.replicache.dev/concepts/db-isolation-level). | Recompute the display from the new base plus remaining edits in one frame. Restrict replay to operations the installed viewer understands. This keeps application code on the host. |
| [Terry et al., *Bayou*](https://courses.cs.washington.edu/courses/csep590/04wi/papers/terry-updateconf-bayou.pdf#page=4) attach dependency checks and application-specific merge procedures to tentative writes. | Send an expected field revision. Let host code check dependencies and return a conflict when needed. A single row revision costs less metadata but an unrelated owner change can block a checkmark. |
| [Lee et al., *RIFL*](https://web.stanford.edu/~ouster/cgi-bin/papers/rifl.pdf#page=3) store completion records atomically with effects and bound retry lifetimes. | Deduplicate assignments as well as appends. Promise recovery only as long as the host retains outcomes. After expiry, show an unknown outcome and refresh before asking the user to act. |

## A small extension to try

1. **View.** Give each row a stable key independent of page position and each editable field a revision. Keep the template revision separate. The [viewer](../crates/kui-cli/src/remote/document/collection.lua) can keep its literal bindings, draft editors and pending indicators.
2. **Edit.** Retain `append(op, inputs)` and try `set(op, key, field, expectedRevision, value)` for booleans and short text. Collapse unsent assignments to the same field. Keep an in-flight edit immutable and hold a later reversal until its predecessor resolves. Leave commands such as publishing online.
3. **Outcome.** Scope operation IDs to the authenticated user, app and collection. On reconnect, check prior outcomes before evaluating preconditions for new work. Return the original decision with a fresh authorized row or explicit removal. Match provisional appends by their origin ID. Retire only the matching edit when the view covers the decision. Preserve rejected input for correction. A snapshot acknowledgment alone frees transport credit.

## Experiment proposed for the release checklist

Drive two simulated writers against the [sample handler](../addons/kit/samples/checklist/main.lua). A sets `done=true` at revision 7. The host commits revision 8 but loses A’s reply. B reopens the task at revision 9. Reconnect A and retry its original operation.

| Recovery policy | Predicted observation |
| --- | --- |
| Repeat the assignment as in the sample | A silently undoes B’s change. |
| Check only the expected revision | B’s edit survives, but A sees a conflict for an edit that succeeded. |
| Look up the operation first, then return the latest row | A learns that its edit succeeded at 8 and sees the reopened task at 9. |

Record the host write count, A’s reported outcome and every rendered value after recovery. Require exactly two committed changes, no spurious conflict and no frame that restores revision 8 over 9. This tests whether keeping receipts earns its storage cost even for an idempotent setter.
