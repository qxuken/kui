# Derived selection review ledger

Twenty distinct reviewers, each with an independent context and a return pass. The first eleven started with a technical focus and received the explicit role on their return pass. The remaining nine started with a named role. Follow-up checks combined inspection, targeted reproductions and reruns by the integrating author. The [measured results](DERIVED.md) distinguish the frozen trial from subsequent repairs. This is a defect review, not a vote.

| Reviewer and hat | Finding | Decision and verification |
|---|---|---|
| D01 · Data integrity engineer | A metatable could hide a duplicate from array enumeration. | Reject non-plain key tables. The reviewer found the first regression vacuous, then confirmed the corrected test fails without the guard. |
| D02 · Interaction state machine engineer | Resume could republish withdrawn input. Duplicate clicks toggled delivery. | Explicit versioned targets and a fresh live poll before resume. [Fault checks](faults.py) exercise both races. |
| D03 · Contract testing specialist | A successful first sample said nothing about provider recovery. | Injected exception, unknown field, changed dataset and valid revision 5. The three bad publications were withdrawn. |
| D04 · Digital preservation curator | A constant positive size could pass the original oracle. | The replay now compares exact quantities over 180 samples. Missing records cannot establish archive completeness. |
| D05 · Temporal interaction designer | Restarting tests hid anchor behavior on eviction. | Native Hold through eviction and restoration in one host. A genuine stream reset clears Hold. |
| D06 · Keyboard accessibility specialist | Inert scrubber controls were focusable. Color alone communicated selection. | Disabled inactive controls and marked active labels. Reviewer reran Tab and Enter to Hold. Speech remains untested. |
| D07 · Composability skeptic | A skipped interruption and an observed one could leave different state. | The [live test](flow_test.py) handles both. Reset is visible. Cursor survival across disconnect is explicitly excluded. |
| D08 · Process supervisor maintainer | The screenshot launcher ignored early provider exit. | Check the headless process and exercise a zero exit shortly after the first publication. The launch must fail. |
| D09 · Real-time systems engineer | Local heartbeats could obscure upstream gaps. | Stream changes propagate across stages. The suspended reader test passed. Updated polling documentation. |
| D10 · Resource budget engineer | Valid deep copies could exceed path capacity on another projection. | Saved-route preflight conservatively reserves ancestry. Host reports the live limit. Reviewer checked 384 and 385 bytes. |
| D11 · Temporal data modeler | “Observed UTC” mislabeled simulated capture times. | Generic Time (UTC) label, producer-specific semantics. Reviewer reran both new Lua suites. |
| D12 · Museum digitization operator | Inspector hid the cost distinction the producer required. | Show measured sizes and unknown explicitly. Native tree checks cover zero, unknown and positive together. |
| D13 · Empirical software researcher | Restarting hosts and refreshing timestamps masked live behavior. | Four real processes with no fixture timestamp refresh. Same IDs received corrected size. Expiry cleared the terminal model. |
| D14 · Privacy and consent designer | Audience, copying and resume behavior were unclear. Long filenames could hide warnings. | Use bounded stage and reader labels and separate warning text. Rechecked by inspection. Local processes still have ordinary account access. |
| D15 · Systems performance engineer | Per-stage delay accumulated. | [Probe](poll_cost.py) at three depths. Faster dispatch trades idle CPU for responsiveness. Open production cost documented with the actual figures. |
| D16 · Desktop product designer | Adjacent windows shared titles. Folder names had little meaning. | Distinct numbered stages and readers with matching next-hop hints. Reviewer checked final titles. |
| D17 · API minimalist and Lua developer | Bare IDs could silently drop stale rows. | All active paths use scoped subset validation. Retained the original project helper for compatibility. It is unsuitable for untrusted keys. |
| D18 · Test reliability engineer | A stale output file could satisfy the saved replay check. | Unlink prior output, require fresh publication, check revision advance on change. The live correction check separately verifies new publication with unchanged IDs. |
| D19 · Offline storage maintainer | Saved origin became invisible after the first hop. | Carry saved origin separately through launch. Test replacement while paused and assert the downstream copy label. |
| D20 · Distributed systems reviewer | Chart could swallow upstream stream rotation or same-ID recall. | Rotate chart publication on source stream changes while following, on recall and on returning to Follow. Native tests distinguish stream identity from row identity. |

No known unresolved blocker for the trusted local subset experiment. Remaining questions include polling cost, missing causes for empty selections, exact audience enforcement, richer data and nonvisual usability. The initial operator failure, the order-sensitive result and the idle CPU increase count against a broader claim.
