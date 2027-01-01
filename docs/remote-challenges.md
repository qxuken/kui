# Twenty challenges to remote Kui

Twenty independent agent reviews of the [current design](remote-overview.md)
and the shop idea, condensed into testable objections. These are role-based
critiques. Actual merchants, users and external maintainers have yet to
validate them. Numeric thresholds below are proposed experiments.

## Should this exist?

| Reviewer | Strongest objection | What would change the decision |
| --- | --- | --- |
| 03 · Small roaster | An install step can lose the impulse sale. A café manager reordering from a stockroom may benefit. | Run a four-week crossover against the mobile site. Count setup and support time per confirmed reorder. Stop if time fails to improve or an order duplicates. |
| 04 · Web developer | Server HTML, native forms, a cached catalog and a little JavaScript are a credible alternative. | Same inventory and checkout backend. Measure first visit including installation, warm reorder, offline cart, lost checkout reply and implementation hours. |
| 13 · HCI researcher | Faster feedback might increase false confidence. | Counterbalance optimistic and confirmed modes. Cut the link before or after commit. Before revealing the result ask whether the shopper believes the order succeeded, failed or remains uncertain. Score unwarranted certainty separately. |
| 20 · Skeptical CTO | Distribution, support and client upgrades could consume all savings. | Have another team ship three unrelated tools and add a workflow after deployment using one unchanged viewer. Over 90 days target 30% fewer engineering and support hours versus their web stack, comparable accessibility and zero lost or duplicate writes under fault tests. |

## Can people trust what they see?

| Reviewer | Strongest objection | Proposed test |
| --- | --- | --- |
| 01 · Typography maintainer | A downloaded face changes line breaks even when the viewport stays fixed. | Change face mid-scroll in a multilingual list. Preserve record, intra-row offset, selection and click target. |
| 05 · GUI toolkit maintainer | [Ordinary form state](../crates/kui-document/src/lib.rs) follows mounted action IDs. Hiding a field can silently remove an in-flight draft. | Hide a field while typing, restore it, then reuse the slot for another record. Keep the text recoverable only for the original field incarnation. |
| 07 · Interaction designer | Local quantities beside an old total can give an incorrect impression of the price. | Change the price while offline. Ask shoppers to identify the last confirmed amount, revised total and order status. Show the difference before confirmation. |
| 08 · Accessibility reviewer | The floating offline notice can cover focused controls. | At 320 px and 200% text, queue two edits and tab through the form with VoiceOver. Verify visible focus, announced state and an explanation of disabled checkout. |
| 11 · Localization specialist | Bidirectional names, Latin IDs and currency can break in different places as fonts change. | Try Arabic and Hebrew names with a Latin SKU and KWD 12.350. Preserve reading order and all three decimals across offline fallback and reconnect. |
| 14 · Platform developer | A validly signed widget may have no build for this OS. | Remove both the preferred face and quantity widget on one of two platforms. Require identical SKU, unit, quantity and quote, or explicitly stop checkout. |

## Who controls the viewer?

| Reviewer | Strongest objection | Proposed test |
| --- | --- | --- |
| 02 · Extension maintainer | [Host bindings](../crates/kui-cli/src/remote/document/host.rs) use literal component names. A collision could change what gets replayed. | Two publishers provide quantity controls in bags and cases. Rotate one key during an outage. Resume its draft only under a verified compatible identity. |
| 06 · Security operations | A valid signature from an unrelated publisher cannot authorize a replacement. Installation and device grants are separate. | Mirror a second approved publisher's package at the expected route. Refuse substitution. Fallback must inherit no extra grants. |
| 12 · Release engineer | Updating several files in place risks a mixed installation. | Kill the viewer at every install step. Restart offline. Require one complete approved version, intact drafts and a consistent dependency set. |
| 16 · Privacy reviewer | Glyph requests can expose unsubmitted text. Plaintext outboxes can cross account boundaries. | Enter distinctive multilingual drafts, sign out, then change accounts. Require content-independent asset requests, no inherited grants and no draft exposure or replay. |
| 19 · Community maintainer | A central public registry could exclude private deployments and forks. | Give two registries a conflicting alias, reverse their order, then disconnect. A locked project must resolve identically or diagnose the missing pin. |

## Where does the architecture break?

| Reviewer | Strongest objection | Proposed test |
| --- | --- | --- |
| 09 · Distributed systems researcher | A host receipt cannot close the gap between an external processor committing and the host recording success. | Use a fake processor. Crash in that gap, edit the cart and reconnect twice. Persist intent and the original quote before calling the processor. Recover one original order or show an unresolved outcome and block automatic resubmission. |
| 10 · Transport engineer | [Whole-record scheduling](../crates/kui-cli/src/remote/link.rs) can put a 64 KiB font ahead of a small receipt for 2.05 seconds at 256 kbit/s. | Compare p95 receipt delay with no asset, a whole asset and paced 1 KiB chunks. Require both streams to progress. Test loss separately from this simulator. |
| 15 · SDK designer | Developers have to know whether a particular widget can honor a replay promise. | Replace the segmented picker with a stepper. Verify identical validation, offline restoration and ordering before review without adding synchronization code. |
| 17 · Infrastructure operator | [One runner](../crates/kui-cli/src/remote/document/host.rs) currently serves one ordinary viewer or up to eight shared collection viewers. A public shop needs private carts and admission control. | Saturate each mode, stall a reader and connect twenty more. Require a usable view or explicit retry guidance within two seconds on loopback. Measure tail latency and check isolation. |
| 18 · Language designer | Promotions could turn bindings into a programming language or require a plugin per rule. | Ship a cheapest-bag-free promotion entirely on the host. Require the unchanged viewer to edit quantities, display the quote and confirm it. |

## What changed already

* [Port Roast](../addons/kit/samples/shop/README.md) tests the language
  designer's criterion. The discount required only host code. Offline
  controls worked, checkout waited, and three different layouts preserved
  the same amount. The price-change and comprehension tests are still open.
* The [package probe](remote-assets.md#what-the-signing-probe-proves)
  reproduced the publisher collision and refused the substitution.
  Rotation, revocation and crash-safe activation remain proposals.
* The [font probe](remote-assets.md#why-a-font-change-is-a-layout-change)
  demonstrated reflow and exposed a mixed-script layout worth investigating.
  It does not test a live swap, scroll anchoring or a screen reader.

**Recommendation.** Keep the public coffee shop as a demonstration.
Pilot repeat orders or internal tools with an existing installation base.
Measure the web comparison before funding a general storefront runtime.
Prioritize durable outcomes and explicit stale state ahead of executing
downloaded extensions.
