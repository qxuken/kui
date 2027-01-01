# Fleet review log

Reviews were staged as each part became executable. Reviewers read the shared worktree. Unless stated otherwise the rechecks were source inspections. The implementation runs are recorded separately in [results](RESULTS.md). The scope is a controlled, same-build LAN trial. The review does not certify production security.

| Hat | Finding and decision | Recheck |
| --- | --- | --- |
| 01 Clock semantics | A global grant minimum could end an unrelated peer. Limit each peer to its own subset. Use a reader-local approval cap. | Rechecked. Added unequal grant coverage. |
| 02 TLS integration | Keep the fixed certificate name and exact pin. Exercise incompatible ALPN, wrong server and untrusted client. | Handshake tests passed. Added separate first-leaf pin checks after re-review. |
| 03 Wire compatibility | Invalid /2 deadline took down siblings. Return stream-local Invalid. Keep exact /1 scope matching. | Rechecked. Regression tests cover epoch, sentinel and sibling progress. |
| 04 File durability | A rejected duration could mutate state. Save a candidate first and abort on ambiguous writes. Document interrupted key creation. | Rechecked candidate installation. Made duplicate revoke harmless and tested it after restart. |
| 05 Authorization lifecycle | Check both steady and issuer wall deadlines before rotation. Distinguish immediate suspension and durable ACK. | Rechecked. Invalid duration and expired gate tests pass. |
| 06 Release portability | Unguarded Unix APIs broke Windows workspace builds. Gate host and dependencies. | Rechecked Windows cross-check and macOS Clippy. |
| 07 Lua event loop | Enforce eight bytes, use a common timing origin and document stdin lifetime. | Rechecked. Decoder attempts include rejected values. |
| 08 Reconnect reliability | A reader racing the first publish could get a terminal withdrawal. Seed both publishers before servicing connections. | Rechecked startup barrier and error path. |
| 09 Maintainability | Inferring profile from the clock obscured wire behavior. Introduce explicit construction modes and named reader fields. | Rechecked. Keep native-only source inclusion for this lab. |
| 10 Test oracle | Synthetic event traces exposed discarded denials, transient access and cached progress. Preserve events, count decode attempts and require fresh samples. | Replayed all three cases. Tightened silent expiry with unchanged Bob readings. |
| 11 Measurement | Separate clock domains. Compare saved issuer deadline directly, measure both clears, use a publisher watermark. | Rechecked. Timing definitions in results. |
| 12 Operator | A dead process or failed cleanup could appear successful. Require actual exit status, bounded waits, joined collector and cleanup before PASS. | Rechecked. Print guest paths before upload. SSH loss remains a manual recovery case. |
| 13 Concurrency | The host could detach a pending writer at timeout. Scope and join the writer while the directory lock is held. | Rechecked. A stuck write can delay shutdown. |
| 14 Performance and I/O | A slow sync starved both publishers in the first run. Isolate writes and inject 2.6 s delay. | Rechecked. Assert progress during each delay, minimum delay and clear before ACK. |
| 15 Fleet test reliability | Capture stream-specific generations, join history and check persisted expiry. Verify denied credentials before retrying revoke. | Rechecked ordering and timing. Reran lifecycle with final assertions. |
| 16 Operator documentation | Specify C toolchain, target paths, guest shell and initial versus renewed TTLs. | Rechecked against commands and host. |
| 17 Distributed semantics | Clarify which pins reload, clock sampling and fresh data after restart. | Rechecked against state and host. |
| 18 UX and privacy | Document automatic approval, retained reports, source positions and the trusted LAN boundary. | Rechecked. The lab measures no UI rendering. |
| 19 Evidence audit | All five summaries matched. Preserve pre-fix evidence and say how the slow-disk progress window was sampled. | Added historical excerpts and the controller window. |
| 20 Adoption critic | Proceed for a trusted LAN trial. Build identity is an operator assumption. | Added joint rebuild guidance. No production sign-off. |

## Remaining limits

The launch environment is trusted. Keep the issuer clock and registry outside rollback scenarios. Rebuild all three roles together, pin peers out of band, keep operator input open and drain reports. Commands can queue behind a write. A lost pre-ACK decision can require inspection after restart. One successor, two streams and three certificate slots demonstrate a lifecycle. Dynamic enrollment, issuer key migration, arbitrary app integration, rendered interaction latency and public deployment remain open.

## Verification

- The fleet test binary passed 25 tests, including tests shared with the runner. The runner with watch-preview and its document integration suite passed 146 tests with four ignored. These totals overlap.
- Both packages passed formatting checks. The fleet package passed Clippy with warnings denied, as did the watch-preview CLI binary with --no-deps. Windows cargo check verified the unsupported-platform path, without exercising fleet networking on Windows.
- The existing watch-mux checker passed the four UI tests, the enrollment check and all three transport fault scenarios. Its verifier built the book, executed the rendered Lua listing, checked the missing marker and compared the earlier tables with 44 recorded runs.
- All three LAN profile summary rows were checked against their traces. Local slow-storage and silent-expiry cases also passed. The [trace guide](RESULTS.md) explains the sampling limits.
