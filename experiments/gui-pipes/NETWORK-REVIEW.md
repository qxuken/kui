# Network watch review

This ledger covers the first, single-connection version. [The follow-up](WATCH-PREVIEW.md) records changes after this review.

Twenty reviewers received separate roles and reviewed the working tree. All twenty returned to assess fixes or scope decisions. Their checks included code inspection and targeted tests. The author ran the complete [fault suite](network_test.py), [native interaction test](network_ui.py), [state tests](watch_test.lua), [Rust checks](../../crates/kui-cli/src/modules/watch.rs) and [measurements](NETWORK.md). Review covered this trusted Mac experiment. It establishes no general security, interoperability or accessibility guarantee.

| Hat | Finding | Decision and verification |
|---|---|---|
| 01 · Concurrency | Close could miss an arriving socket handle or allow a late slot write. | Check closed under each corresponding mutex. Reviewer confirmed both interleavings by inspection. The Rust late-delivery test checks the sequential case only. |
| 02 · Clock and leases | A render callback could cross expiry before the next panel. | Check after each callback and again before returning the frame. Fake time advances during both renders. The inspector receives nothing after an expired first render. |
| 03 · Protocol maintenance | Invalid records could cause perpetual reconnects. | Malformed complete records terminate. Framing tests include unknown variants, trailing bytes and size limits. Lua tests check no retry. EOF can retry. Documented same-build format. |
| 04 · Lua plug-in developer | A mapper could mask a change of source identity. | Check exact fields and stable source before each mapping. Both mapped and unmapped switches withdrew the watch in the socket test. |
| 05 · Data semantics | Simulated timestamps looked like real observation times. | Recipe-specific preview and live captions, including for command-line approval. Tested a rescan moving the same accession in time. |
| 06 · Quantitative methods | Completed-delivery samples can hide a stalled reader. | Added time-weighted age through the end of the window per reader and reported the worst p95. Kept delivered latency and counts separate. |
| 07 · Interaction design | A speed change silently reset local choices. | Preview explains resets. Link control warns about reset and the reopened header identifies fresh defaults. Inspected the narrow window and tested reset state. |
| 08 · Accessibility | Bare A could approve a read. | Removed that shortcut. A native trial then found Tab stuck at the shortcut handler. Added Tab forwarding. Author and reviewer both ran the native focus, Enter, click, resize, cut and Stop test. |
| 09 · Performance | Creating a new clock timer per delivery might waste CPU. | Reuse the earlier wake. Eight capture readers each scheduled five timers for 89 deliveries in one trial. Attribution of CPU savings remains inconclusive. |
| 10 · Test reliability | A generation match could signal recovery before live data. Sibling progress could occur after resume. | Wait for both first deliveries, verify advancement during suspension and wait for a complete live generation event. Re-reviewed the initial log creation race. |
| 11 · Release engineering | Unsupported platforms would get a vague launch timeout. | Check macOS before staging. Formatted Rust and checked the macOS dependency and private hook. |
| 12 · Overload | Constant retries could synchronize failures. | Capped exponential backoff with jitter and progress reset. Eight losses simulated. Launcher admits eight readers. No 17-client saturation claim. |
| 13 · Reconnection | Stop at the lease boundary could be discarded. | Bind Stop to approval across retries. Fake-clock tests include exact expiry, a new connection within the same approval and a later distinct approval. |
| 14 · Consent | A screenshot could contradict the no-copy promise. | Removed the guarantee. Show the capture destination before startup and during preview, with a live capture indicator. Inspected preview and live captures. |
| 15 · Minimalism | Rust knows one row schema. | Kept private. A second genuinely different payload must exercise a replaceable codec before promoting it. |
| 16 · Publisher lifecycle | Sampling continued after every grant had ended. | Cancel sampling on withdrawal, expiry and last revocation. Keep the lightweight denial endpoint until expiry for reconnecting readers. Fault test confirms publication stops. Full 15-minute expiry path inspected only. |
| 17 · Consumer author | A throwing view could conceal host controls. | Guard both callbacks. Clear the binding and offer explicit reapproval. Tests exercise a throwing view and expiry in each callback. Reviewer separately injected an inspector exception. |
| 18 · Simulation fidelity | Independent lanes with identical jitter can misrepresent congestion. | Report limits per reader and refrain from shared-link extrapolation. A shared bottleneck and independent jitter remain separate experiments. |
| 19 · Trust and authority | Trusted components can retain copies. | Explicit synthetic-data and retention warning. Show destination when saving a shot, including command-line launch. No sandbox claim. |
| 20 · Product operations | One reader crash took down siblings via the launcher. | Report failures individually and keep supervising. Killed the first process and checked that the second reader kept advancing. |

## What is still open

The next technical challenge at review time was independent withdrawal when a connection was stalled. The trial bounds authority with local expiry and a managed view. It cannot revoke a screenshot or guarantee the instant a sleeping OS replaces a surface. Concurrent teardown was reviewed by inspection. A general transport would need stronger scheduling, allocation and admission tests. The trial also leaves independent authorship, broader assistive technology coverage and comparative user testing against files, links and direct integrations open.

The first reverse measurement stopped after four completed cases because a reader appended another post-window delivery between snapshots of the source and recipient logs. [The interrupted run](network-interrupted.jsonl) is retained separately. The harness now ignores observations from publications after the measured window. The full reverse sweep was repeated. No incomplete pair contributes to the reported results.
