# Watch lab review

Twenty independent hats reviewed the working tree and returned to check decisions or fixes. Most reviewer checks were source inspection. The author ran the integrated tests. These decisions cover the trusted loopback experiment. Later changes have their own review record.

| Hat | Finding and disposition |
|---|---|
| 01 Concurrency | Saturated cancellation could kill the pool. Reap closed inboxes on the worker, drain queued opens on failure. A race with idle retirement can still require one retry. |
| 02 Fairness | A continuous tail of new IDs could postpone older streams. Snapshot a round, drain bounded control work between fragments. Tested churn. |
| 03 Authority | Reject stale queued opens, expire readers during active traffic, observe queued denial before retry. Lua fake-time checks cover terminal ordering. A denial still in transit can be lost. |
| 04 Wire maintenance | Shared strict body decoder, separate frame markers. Deliver queued terminal before read EOF. Count fragment bytes. A simultaneous write failure may still interrupt delivery. |
| 05 Fault injection | Release one slow credit then hold the next. Require original registration still live briefly during stall, new TLS before forced close, every active reader recovered, stopped and denied readers stayed empty. |
| 06 Memory | 64 maximum values can occupy roughly 24 MiB for latest, pinned superseded and partial or queued values. More viewers can pin more. This excludes allocator, queues, TLS and app copies. Fixed sample windows. Tested 64 partial retirements. |
| 07 Simulation | Share the serialization clock, carry up to 2 ms scheduling error. Per-frame jitter and differing reset behavior remain explicit. |
| 08 Methods | Discarded pilot crossing warm-up. Filter by sequence, count missing samples, report both orders and delivery counts. |
| 09 Release | Shared simulator also compiled by other tests. Avoid preview-only cfg there. Default install remains gated. Earlier preview size figures do not describe this binary. |
| 10 Recovery | Silent peer could collect retries forever. Added connection progress timeout plus terminal-aware delayed ACK failure. |
| 11 Interaction | Immediately mask issuer-revoked data, distinguish age and delay, remove cycling bar, show grant end, count rows from same render sample. |
| 12 Accessibility | Scroll whole page, stack narrow controls, preserve Stop/Open path, skip expired focus targets. Keyboard smoke test passes. Revoke focus destination and assistive tech remain unverified. |
| 13 Minimalism | Local registration never crosses wire. Per-connection IDs and explicit shared/direct endpoints replace dummy channels. |
| 14 Real-time UI | Scope numbers to headless Lua delivery. Synchronous expensive callbacks still block UI. Per-fragment scans need profiling. |
| 15 Operations | Listener setup errors propagate, accept retries back off. Reap idle pools early. Persistent accept failures need diagnostics. |
| 16 Regression | Recheck after accept and handle false payloads. Tests cover denial in callback. The legacy partition check once saw lost just before expiry. Map Unix blocking read timeouts to expired. Rerun passed. |
| 17 Test quality | Drive the real reaper with a saturated queue and healthy sibling. Verify pinned revision then latest on ACK, never mixed fragments. |
| 18 Transport | Limit to one host clock. Expire silent viewers even with all credits held. TCP retains a shared failure domain. |
| 19 Lua API | Bind Stop and Revoke to approval through retries, other actions to generation. Exercise delayed ACK release. |
| 20 Product | Retain private experiment. No general speedup or reliable event delivery. Report missing values alongside the overload age. |

Final pre-session release run of [check.py](check.py) on poor link, milliseconds, sampled on the app timer.

| Fault | Reader denied | Second TLS observed | All active fresh | Most logical retries |
|---|---:|---:|---:|---:|
| Server drop | 106 | 863 | 2575 | 1 |
| Ten seconds silent | 110 | 5472 | 8080 | 2 |

The denial precedes each fault. Both runs ended at two total accepted TLS connections. An individual reader can expire before the connection watchdog. GUI controls, fake-time tests and the prior Pulse, GUI pipes, control and process fault checks ran separately. The Rust CLI and document suites passed 140 tests with four ignored. Earlier explicit client-cut trials were superseded by server-side faults. A keyboard test that mixed pointer selection and Enter timed out. The final test uses actual Tab and Enter for Stop and Open.

## Pass 1 · Authenticated sessions

The same twenty hats reviewed the implementation again and returned for follow-ups. Decisions and limits by reviewer number from the table above follow. Reviewers mostly inspected the source. The integrated checks ran separately.

- 01, 03, 04, 10, 16. An expiring session could leave a stale reader live. Added the admission preface, capped each lease, propagated the limit through Lua and made session cutoff terminal even before first delivery. The pre-delivery unit test exercises the state transitions. A transport loss before first value can cause a fresh admission attempt.
- 02, 07, 18. Inactive clients used to enter the scheduler. Deny before opening, close a revoked connection after bounded drain, use one client setup timeout and include session expiry in idle wakes. Enqueue and TCP delivery remain unbounded by the one-second drain.
- 05, 17. Distinct source IDs, count callback entry before decoding, require frozen counters during the stall and validate sibling progress before it. The test uses three enrolled identities and two separate data sources. It also tries an unlisted identity, missing credentials, wrong server certificate and an excluded source with a real grant.
- 06, 13, 15, 19. Use one native signing resolver per identity, share the maximum enrollment lifetime constant, clean up at logout and expiry, and ignore queued UI events. Asynchronous teardown and garbage collection offer no memory-erasure promise.
- 08, 09, 14, 20. Both endpoints need matching builds. The session server requires TLS 1.3. Kept the first measurements separately and repeated two workloads with sessions. No setup or frame performance inference. Documented the change in default.
- 11, 12. Distinct logout screen with live region on a container. Narrow keyboard sign-out and simulated app expiry pass. Screen reader announcement remains unverified.

The CLI and document suites passed 141 tests with four ignored. Feature-enabled Clippy passed with warnings denied for the CLI, as did a default CLI check. Three native dashboard checks, the fake-clock suite and the session isolation run passed. In one authenticated mixed run the held reader was denied after 116 ms. The replacement connection was observed after 839 ms and all survivors had fresh values after 2,352 ms. For the silent-peer run the respective observations were 175, 5,553 and 8,135 ms. These are isolated observations, not latency guarantees.
