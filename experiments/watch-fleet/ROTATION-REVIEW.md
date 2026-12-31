# Review of rolling credentials

[Experiment and traces](ROTATION.md) · [Controller](rotate.py) · [Native host](src/rotation/mod.rs)

The review ran alongside implementation in batches. Each row records a distinct reviewer, the issue or decision, and what was checked again. Source rechecks complement the release runs. A controlled LAN result does not certify an Internet service.

| Hat | Finding and resulting change | Recheck |
| --- | --- | --- |
| 01 Mux lifecycle | Snapshot the acceptor and policy as a pair. Close gates before shutdown and clear the accept slot before joining storage. | Native ownership and drop order checked. |
| 02 Compatibility | Snapshot removal alone leaves established access live. Close every grant gate of the revoked device. Keep protocol selection explicit. | Rechecked revocation and legacy ALPN isolation. |
| 03 Reactive UI | Promote both meters together only when current and fresh. Old callbacks must never reactivate data. | Rechecked catch-up and registration handling. |
| 04 TLS integration | Verify the exact enrolled device on each issuance, including handshakes accepted before a policy change. | Rechecked control ALPN, pin and request type checks. |
| 05 Simulator | A fresh control lane has deterministic first delay and no shared congestion with data pools. | Documented fixed draws and independent shaping. |
| 06 Resource bounds | Accepted sockets on Darwin could retain nonblocking mode. Individual timeouts could accumulate. | Rechecked explicit blocking mode, connected I/O deadlines, expired queued calls and port limits. |
| 07 Durable state | A second write could replace an outstanding writer. Serialize commands and make pairing retry idempotent. | Guard checked. Queued rotation and revoke survived restart. |
| 08 Lease lifecycle | Old handshakes can finish. Retain original bounded gates, make revocation cover overlapping pools and limit the number of leases. | Rechecked per-device gates and bounded overlap. Serials are diagnostic. |
| 09 Availability | A queued revoke could wait behind fresh pairing or an automatic rotation. | Confirmed operator priority, immediate suspension on dequeue, and continued eligible renewals. |
| 10 UI regression | A lagging candidate could regress after loss. Keep per-publisher floors and give initial opens their five seconds. | Reviewer replay and [handoff test](handoff-test.lua) verify suppression, late wakes and counter reset after a gap. |
| 11 Offline client | A persistent epoch conflict looked like an ordinary transport fault. Stop renewal and clear on pin conflict. | Rechecked issuer continuity, source-count rules and 5.3 s cadence. |
| 12 Host portability | An empty static policy on a dynamic server exposed a misleading end_session handle. | Native owner now keeps the handle private. Windows builds the unsupported-platform path. |
| 13 Test assertions | Check both stream histories and Bob’s permissions across launches. Require an EOF after the fault and later recovery. | Rechecked restart lower bound, all Bob phases and interval cutoff. |
| 14 Controller | Buffered events could appear to prove recovery. Direct denial could clear without a gap signal. Cleanup could mask errors. | Rechecked fresh timestamps, clear events, durable epoch floor, local slow storage and process cleanup. |
| 15 User authority | A fixed slot identifies a device. Human consent, grant inspection and arbitrary device selection are absent. | Rechecked disclosure and operator assumptions. |
| 16 Technical writing | Pin checks compare counts. Meter sampling has a final conservative span. | Rechecked both qualifications and clarified which trial keeps readers alive. |
| 17 Evidence | Separate promoted pools from attempted ones, and first visible set from pairing alone. | Matched six summaries. Excerpts can omit switches. |
| 18 Lab operator | Document bearer transfer, private scratch files, local and guest cleanup, restricted ports and limits. | Rechecked instructions and controller docstring. |
| 19 Counterexamples | Clearing one pool can precede denial of another. No promise of atomic cross-pool withdrawal. | Rechecked the temporary-gap qualification against the reader. |
| 20 Final maintainer | A local pin conflict could pass as server denial. Inspect drained histories in all four denial checks. | Focused checker test rejected the local conflict. |

## Verification

- Fleet Rust tests passed 28 cases. The CLI and document suites with watch-preview passed 146 cases with four ignored. They share some tests. Both packages passed formatting and their scoped Clippy checks. The Python controllers passed Ruff. Windows cross-check exercised only the unsupported-platform path.
- The earlier manual fleet trial ran locally. The four desktop controls, enrollment scenario and three watch fault cases passed. The book built, the executable listing ran and the original watch table verifier passed.
- Release builds ran on all three OS instances. Lost issuance response, offline return, delayed writes, abrupt server restart, revocation during rotation and durable denial are covered by the [trace guide](ROTATION.md). A failed first attempt at the queue test sent escaped line breaks to the command reader. The corrected test sends two actual commands in one write.

- After strengthening the denial oracle, the local crash test and [another poor-link LAN run](traces/rotation/confirmed.txt) passed. Alice had five visible pools and maximum intervals of 278 and 297 ms. Bob returned after 20,370 ms offline in 560 ms.

## Limits to carry forward

A functioning registrar and valid device identity are required for recovery. There is no automatic rollover of the last trusted pin. Compromise recovery is a different operation from scheduled key replacement. Restart assumes trusted issuer time, storage and consistent source semantics. Existing sessions can continue until their deadline during planned rotation. Suspension takes effect in the running issuer before the revoke commit, with no durable promise until its acknowledgement. Blocked storage can delay shutdown. The trials exercise synthetic counters on separate simulated lanes, with no pixel, CPU or shared-bottleneck measurements.
