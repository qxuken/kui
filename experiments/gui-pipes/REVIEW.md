# GUI pipes review and disposition

Twenty independent reviewer agents examined the prototype in batches of three or fewer. Every reviewer received a follow-up after fixes. The review covered the [held-out experiment](README.md) and the local demo. Several checks were by inspection. The re-review column identifies the evidence used. A closed defect here only means it was addressed within that scope.

| Reviewer | Challenge | Decision and re-review evidence |
|---|---|---|
| G01 · identity | A queued toggle could pin a newer revision of the same row. | Stamp chart actions with the selection serial. Replaying the stale toggle preserved mode, serial and output. Stop remains unconditional. |
| G02 · ordering | Locale-sensitive string comparison rejected Z before a. | Compare token bytes. Reviewer checked forward, reverse and prefixes under four locales. |
| G03 · persistence | Repeated save and recall eventually exceeded the ancestry limit. | Pure recall preserves ancestry. Stage actual projections before publishing. A hundred recalls passed. Refusal at 384 bytes left the previous user selection intact. |
| G04 · liveness | Source death appeared as deliberate stop. | Carry the upstream reason when a live replacement disappears. Native expiry and recovery checks distinguished offline and stopped. |
| G05 · algorithms | A greedy planner might sacrifice diversity, count or tie order. | Retain the algorithm. Reviewer independently checked 287,225 additional small cases. That auxiliary enumeration was ad hoc. The committed suite checks 1,255. |
| G06 · test reliability | A slow interval between processes expired test fixtures. | Refresh only live fixtures just before test startup. Reviewed explicit expiry cases separately. |
| G07 · keyboard | Inactive bars took 32 Tab stops. | Disable inactive actions and explain resume. Native test verified one Tab and Enter restore Follow. |
| G08 · local data | Temporary saves looked persistent and the old path could overwrite unrelated files. | Label session copies, isolate the directory, lock the writer, refuse unrecognized files and create unique save temporaries. Rechecked by inspection. |
| G09 · time | Displayed times could be mistaken for Harbor occurrence timestamps. | Document and label first observation. Reviewer injected a 20-second rollback and checked ties and ordering. |
| G10 · emergence | A private plan does not prove arbitrary output chaining. | Added the offline second-chart test. Reviewer accepted this narrower closure check by inspection. Reusable picks remain an open design question. |
| G11 · lifecycle | Late input could act on a reopened identical revision. | Increment host generation. Reproduction rejected stale input and accepted fresh input. Tightened the test to check actual planner allowance. |
| G12 · offline | Opening a copy originally required starting both producers. Another save could change an open copy. | Launch saved readers alone and read once. Second re-review verified the file replacement test by inspection. |
| G13 · resource bounds | The file size check ran after allocation. | Preflight regular files and check again after reading. A 131,073-byte fake file triggered zero reads. A hostile race still requires a capped read on one open descriptor. |
| G14 · representation | Empty objects and nulls could turn into empty Lua tables. | Accept only the internal writer's round-trippable encoding and genuine empty arrays. Reviewer inspected rejection of {} and [null] plus recovery to []. This is private spool behavior. |
| G15 · visualization | A fictitious 1 B peak hid empty, zero and unknown data. | Separate scaling and measured peak. Add distinct markers and accessible descriptions. Reviewed native peak assertions and inspected markers. |
| G16 · integration | Counts and the first ID could conceal incorrect displayed order. | Read rendered node text on both routes, exercise Next through all seven IDs and wrap. Reviewer checked the assertions. Pixels and screen-reader speech are separate questions. |
| G17 · agency | Stop appeared to control unrelated readers. | Launch a chart only on the selection route. Label Stop selection and its scope. Reviewer checked route branches and one-shot replay. |
| G18 · fault recovery | A failed projection kept stale output alive. Repeated polls then retried it indefinitely. | Retire rejected live output, cache failed revision and clear warning on success. Second recheck forced heartbeat at serial 2 and recovery at 3. |
| G19 · experimental validity | Post-freeze repairs might hide necessary integration changes. | Replayed the original archive and recorded the runner hash. Reviewer verified the harness-only diff and 11 invocations. Added concurrent IPC checks separately. |
| G20 · compact layouts | Stop clipped on narrow windows and short windows lost rows. | Keep Stop above a scrolling body and stack actions. Reviewer inspected 350×390 and 440×440 frames with 32 events and checked the handler. No small-window pointer study. |

The remaining risks are deliberate limits of the trial. The processes trust local code. A race between stat and read can defeat the allocation preflight. The tests do not establish protected data handling, portable interoperability, accessibility parity or a product advantage. A new planner output interface would change the premise of the frozen challenge, so it was left for a separate trial.
