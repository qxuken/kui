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

## Pass 2 · Reference and book

All twenty reviewers read the [reference](../../docs/watch-protocol.md), [chapter](../../docs/book/src/watch.md) or related measurement notes through their original hats. They returned to check the revised material against source during verification. The top corrections were these.

| Reviewers | Correction or check |
|---|---|
| 01, 02, 10 | Describe five seconds as a progress threshold. Queue and scheduling delays can extend it. Distinguish socket retry from reopening one read. |
| 03, 04, 20 | Include enrollment expiry and listener-local revocation. Explicitly separate authenticated admission from grant-only mode. |
| 05, 15, 17 | Refresh the synthetic source on every clock tick, and make the listing itself executable in verification. |
| 06, 14 | State where queues are bounded and why synchronous Lua still matters. |
| 07, 08, 09 | Clarify link shaping after setup, describe measured delay instead of inferred bandwidth allocation, and require a matching build. |
| 11, 12 | Add a keyboard path through Stop and Open and verify it in the book's default session. |
| 13, 16, 18, 19 | Keep a single small read in the chapter. Clarify prior lease cutoff during renewal and give all three link profiles. |

## Pass 3 · Verification

The same hats checked claims against source, tests, recorded measurements or rendered output. Author-run checks on macOS with mdBook 0.5.4, Python 3.14.8 and Lua 5.5.1 covered the following.

- [verify.py](verify.py) built the release runner and the book, checked the table of contents, rendered Lua listing and local file targets, ran the listing in a temporary app and observed `Queue depth 4` with exit code zero. Removing the opt-in marker caused the expected refusal. The first checker looked for an unhashed toc.js file. The final check uses mdBook's toc.html.
- Both ordinary-reader tables matched 44 recorded runs at displayed precision. Reviewer 08 demonstrated that changing a workload label could escape a positional check. Added exact label validation. Reviewer confirmed rejection of a changed label. Reviewer 09 checked the verifier's documented prerequisites and invocation.
- [check.py](check.py) passed four UI scenarios including the default session, Tab to Stop 3, Enter twice, Resume 2, Revoke 4, Drop connection and End session. The enrolled client checks passed. Final fault repeat in session mode observed grant denial after 179 ms, replacement connection after 874 ms and full survivor recovery after 2,417 ms. The stall repeat observed 160 ms, 5,396 ms and 8,412 ms respectively.
- Source review covers the retry jitter formula and inactivity threshold. The timed assertions check end behavior. The test injects app expiry instead of waiting 15 minutes, and separately runs actual short native session expiry. Inspected narrow and wide layouts. No physical screen reader, Linux runtime, production identity provider, WAN, packet-loss or adversarial peer validation.

No open review blocker for the documented local scope. The earlier release limits and explicit gaps remain. This process does not certify safety for public deployment.
