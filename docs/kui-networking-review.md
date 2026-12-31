# Review record for the networking proposal

[Design](kui-networking.md) · [Experiment notes and reproduction](kui-networking-evidence.md)

Six reviewer agents worked in successive passes. Three reviewed the evidence, challenged the proposed interfaces before drafting and inspected the executable model. Three different reviewers read the draft as a protocol implementer, first-time developer and product architect. Reviewers returned after changes. Their checks are specific to the design and examples. The earlier [composition](kui-composition-review.md), [local pipes](../experiments/gui-pipes/REVIEW.md), [selection](../experiments/gui-pipes/HATS.md), [transform](../experiments/gui-pipes/TRANSFORM-REVIEW.md), [native delivery](../experiments/gui-pipes/NATIVE-REVIEW.md) and [shared placement](../experiments/gui-pipes/SHARED-REVIEW.md) reviews cover different snapshots.

## 1. Audit the experiments

| Reviewer | Criticism | Resolution |
|---|---|---|
| Evidence auditor | A separate Folio channel still intercepts witness records and can block. Old stall reports describe an earlier host. | Point to current code. Separate the trusted loopback viewer, the TLS experiment and a future deployment. Label the one-byte edit, note size, historical medians and individual prefetch timings separately. Rechecked against the reports. |
| Composition historian | A successful local pairing cannot prove networked authority or semantic compatibility. | The guide identifies which local trials ran and which network, protected and independent-host conditions remain open. |
| SDK reviewer | An attractive diagram can leave a reader without a path to working code. | Link the existing selector, original search control and handler, native launch commands and local tests. Add entry points to the root README, runner guide, experiment and earlier design notes. |

## 2. Challenge the design before drafting

- **Architecture critic.** Declaring “estimated bytes, 4 KiB blocks” is insufficient. Two correct producers could disagree on what gets rounded. The watch pins an accounting rule and aggregation scope. Its test actually changes the order of two transforms.
- **Network critic.** One session for everything risks blocking an editor behind a stalled guest. Keep per-reader reservations, independent guest lifetimes and a sibling-progress rejection test. A transport choice alone cannot establish fairness.
- **Example critic.** A stale callback can carry a perfectly plausible row key, revision and credit. Bind the callback to an attempt and a single ticket. Distinguish a live empty result from a withdrawn branch.

## 3. Exercise the small model

[Implementation](../experiments/gui-pipes/watch_model.lua) · [Tests](../experiments/gui-pipes/watch_model_test.lua)

The initial example returned an unscoped subset and only tested an old credit against its old binding. The revised example preserves binding and profile at handoff. It reuses ordinal 1 with different content on a fresh binding, presents an old ticket on a current binding and proves the current ticket still works. A stale open, close and withdrawal cannot displace the new binding.

A return review found a false positive. The profile-change example reused the previous revision, which independently invalidated the watch. The profile and epoch tests now use fresh revisions and assert the rejection reason. Independently removing the profile or epoch check in a temporary model makes its corresponding assertion fail. The negative control with a false profile declaration still succeeds. No protocol can infer the correct calculation from a number alone.

## 4. Review the guide as a reader

| Reviewer | Question | Change and return check |
|---|---|---|
| Protocol implementer | Can a waiting status consume credit? Can an uncertain ID execute a write? | Specified waiting, withdrawal, spent tickets, ordering, reopening and the limits of consecutive revision checks. Lookup is read-only. Submit checks continuity and duplicates together with the effect and receipt. Reviewer ran the model tests. |
| First-time app developer | How do I connect two existing tools, and why does order change the answer? | Lead with the actual local chain and selector. Pin first, show empty before pausing and restore live input. Reviewer checked the revised walkthrough. |
| Product and offline safety | Could a private draft smuggle protected data into a new audience? Does a receipt prove delivery? | Require retention approval before journaling, account isolation, audience checks on release, accessible branch controls and explicit uncertainty. Distinguish stopping retries, undo and evidence of receipt by a person. Reviewed as proposed policy only. |

## 5. Final disposition

No review finding blocks publication as a design proposal. The tests establish selected local behaviors and one real loopback reconnect. They do not establish a cross-host protocol, enforce revocation on real screens or prove that users can safely predict sharing. Those are [reasons to reject or revise the next implementation](kui-networking.md#what-would-change-the-decision).
