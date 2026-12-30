# Composition review record

**Disposition: ready for a small experiment.** All 20 assigned reviewers rechecked their own findings. Eighteen closed them on the first revision. R12 and R14 requested further fixes and checked those fixes again. Zero reported document findings remain open. This says nothing about whether the implementation will pass. These were AI subagents using the same repository and model, not independent customers, auditors or research participants.

Read the [retrospective](kui-retrospective.md) for the evidence, the [design](kui-composition.md) for the proposed interface and the [trial plan](kui-composition-trials.md) for conditions that can reject it.

## How the decision changed

Before drafting, three distinct design briefs argued for different homes for composition.

| Brief | Strongest claim | Decision and remaining disagreement |
| --- | --- | --- |
| `pipes` | The output of a user's brush must be usable as another source. A multi-pane layout alone adds no new composition. | Require a derived offer and a saved graph with inputs and outputs. Restrict substitution to compatible semantics, coverage and authorized audiences. |
| `minimalist` | Channels, native slots, file exports and links may suffice. A dedicated app can own connectors. | Keep that app as the baseline and keep Core unchanged. If a new consumer needs privileged integration anyway, stop there. |
| `authority` | Independent lifetimes, grants and supervision determine which compositions are safe. A syncing note is a disclosure path. | Start in a trusted workspace with separate panes. Decline arbitrary in-process extensions and unrestricted forwarding. This sacrifices some of the freedom of ordinary pipes. |

The resulting wager is intentionally small. A new consumer should be able to inspect and consume a user's saved output with the same contract as a direct source. The design team must not know the held-out task before the freeze. An attractive chart or a faster reconnect cannot substitute for that evidence.

## Record of the review loop

Local branch `prototype/emergence` descends from `9299041b`. The reviewers saw the original draft `c9b1dd32` before any edits. The first revision is `edc3425e`. The subsequent changes split trial D's write timelines and fixed the retrospective's shop probe link. Use `git diff c9b1dd32 edc3425e -- docs` and `git diff edc3425e prototype/emergence -- docs` to inspect the changes. The table summarizes reviewer responses. Section numbers refer to the design unless marked retrospective. A–D refer to the proposed trials. Every “closed” entry means the reviewer accepted a documented rule and a way to check it.

| Reviewer and angle | Objection | Resolution checked by the reviewer | Pass |
| --- | --- | --- | --- |
| R01 · Unix tools | Filtering a tail can turn older matches into a false empty answer. | §3 carries coverage through nesting. B distinguishes an empty visible window from an empty dataset. | Closed 2 |
| R02 · Native Rust | Resolving a weak channel handle may resurrect a prior version. A filtered channel has new identity. | §1 retains the current cut and logical keys. D pins v1 while dropping v2 references. Counter remains unchanged. | Closed 2 |
| R03 · Product economics | All nine integrations could pass while a browser wins. | B adds a maintained browser control, matched access requirements, time and total engineering cost gates. | Closed 2 |
| R04 · Streaming | Delayed controls could kill a new watch with a reused ID. | §2 fences all records and callbacks by session, watch and generation. A checks stale terminal and credit events. | Closed 2 |
| R05 · Contract evolution | Redaction can remove a required label. Novel enums can hide failures. | §2 negotiates after authorization. B tests reduced fields and unknown severity. | Closed 2 |
| R06 · Accessibility | Keyboard drag alone cannot demonstrate a nonvisual brush or safe focus recovery. | §4 and B cover equivalent range editing, spoken preview, focus and stale assistive actions. | Closed 2 |
| R07 · Governance | A count can reveal a display-only row. Consent alone cannot permit onward use. | §4 intersects ancestor policies. B includes a denied nested count and a separate source-approved aggregate. | Closed 2 |
| R08 · Offline lifetime | A silent partition and sleep can resurrect private rows. | §4 requires bounded source renewal, blanking and revalidation. C includes wall-clock rollback and owner changes. | Closed 2 |
| R09 · Virtual lists | Offscreen copy uses indices. A delayed reply could copy different data or bypass approval. | §4 pins the displayed selection. B demands exact approved bytes or unchanged clipboard through menu and keyboard paths. | Closed 2 |
| R10 · Interaction design | Selecting keys, watching a fixed interval and following future brush moves can look identical. | §3 names all three and defaults to keys. B tests user predictions and actual delivered IDs. | Closed 2 |
| R11 · Worker isolation | A worker can block reading its pack before the current turn watchdog starts. | §5 and C require a pre-transfer deadline, independent cleanup and a repeated blocked-start fixture. Current code still has this gap. | Closed 2 |
| R12 · Durable writes | Expiry could permit duplicate work. The first revised test conflated lost and delayed requests. | §5 requires persisted intent and proof or a hold. D now separates committed-but-uncertain from delayed-and-fenced. | Closed 3 |
| R13 · Flow control | Thirty-two full windows and pending copies consume the whole budget before decoding. | §5 reserves turnover and control space before credit. A forces refusal, cancellation and progress at saturation. | Closed 2 |
| R14 · Historical accuracy | Wrong column for a slot edit, mixed protocol generations, then a broken link. | Retrospective §§4–5 separate 1,839 → 142 B from toggle, FOLIO/02 guest retry from /03 server translation, and link to the existing shop probe. | Closed 3 |
| R15 · Language design | A small acyclic recipe can expand exponentially. | §3 caps input and expansion before any open. C uses doubling, depth and shared-branch cases. | Closed 2 |
| R16 · Device integration | A picker could deliver a result to a replacement instance or changed upload target. | §5 binds single-use activation and separate transfer permission. C requires no delivery or renewed prompt after replacement. | Closed 2 |
| R17 · Operations | Fresh empty responses can hide stopped ingestion. | §5 separates delivery from watermark progress. A freezes ingestion, resumes with a late event and checks replay or an explicit gap. | Closed 2 |
| R18 · Binding portability | Node can collapse adjacent i64 values after conversion to doubles. | §2 specifies exact encodings and pre-conversion refusal. D checks precision boundaries and distinct string keys. | Closed 2 |
| R19 · Research methods | Calling the already specified planner “unforeseen” makes the claim unfalsifiable. | B freezes components before an independently withheld task. Neither the pairing matrix nor a tie can rescue a failed task. | Closed 2 |
| R20 · Ecosystem | A single host can impose a vendor gate even if all endpoints interoperate. | B requires a second implementation to import, repair and rebind a stripped recipe before claiming portability. | Closed 2 |

## What remains genuinely unresolved

1. **Is there recurring user value?** No held-out consumer, comparative browser workflow or usability study exists. The time, staffing and sample thresholds are proposed product gates. A credible comparison might cost more than the product can justify.
2. **Is a bounded replacement sufficient?** A 256 KiB encoded payload would occupy about 8.2 seconds at 256 kbit/s, before propagation. The decoded limit is a memory ceiling. It is a poor target payload. Test smaller explicit windows, cancellation and progress under load before adding a delta protocol. Lossless events remain a separate requirement.
3. **Can the platform enforce its promises?** Trusted panes, accessible copy interception, expiry across suspension, startup supervision and cleanup need platform-specific implementation and fault evidence. Deny protected use on failing platforms. Revocation cannot undo prior disclosure. Existing demos use trusted local processes.
4. **Will vocabulary fragment?** A second host, independent adapters and genuinely unfamiliar data contracts may expose costs hidden by one team. If so, prefer a dashboard with connectors. Keep snapshot export and links useful even if live composition loses.
5. **Where should stronger consistency live?** The witness experiments demonstrate useful detection and a stale-read race. No cached observation proves global freshness. Requiring every view to solve independent confirmation would impose cost on unrelated local programs.

**Next decision.** Fund only a read-only local proof with a saved, reusable output, a direct-channel control and an independent held-out task. Keep new runtime dependencies, protocol standardization, public executable distribution and production authorization out of that first decision.
