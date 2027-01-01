# Shared transformation review

Twenty reviewers inspected the implementation from different roles. All returned to review the decisions or fixes. The results below distinguish code inspection from executed tests. [Measurements](SHARED.md) cover the trusted, local, synchronous prototype.

| Hat | Finding | Resolution and evidence |
|---|---|---|
| S01 · Transform semantics | Empty decoded arrays have a marker and publishing may mark a mapper-owned array. | Normalize empty inputs and detach all results. Empty identity and reuse passed with both placements. |
| S02 · Lua ownership | A retained mapper buffer could change a heartbeat under the same revision. | Copy scalar rows including at the last boundary. A test mapper poisoned its own buffer with a timer. The next renewal kept the published label. |
| S03 · Compatibility | Whole floats and empty tables can distinguish a Lua edge from JSON. | Normalize validated integral fields and deliver plain empty rows. Four-stage tests include whole floats at 10¹⁵ ms. |
| S04 · Failure isolation | An error with a throwing formatter could prevent withdrawal. | Log a generic message for non-string errors. A middle-stage exception withdrew data, same-revision renewal stayed unavailable, a fresh revision recovered. |
| S05 · UI lifecycle | Launcher IDs could exceed ancestry before a fourth transform. Check a real interactive boundary. | Compact UUIDs and two pairs around a pausable panel. Both placements reopened with identical rows and a fresh session. |
| S06 · Identity | Short synthetic IDs could hide real launcher limits. | Tested full UUIDs and exact path lengths 384 and 385. The eight-stage probe is a harness case. Four is the interactive limit and may still exhaust ancestry. |
| S07 · Statistics | Missing slow observations could bias percentiles. | Require two complete runs for latency comparisons. Verified the guard rejects a singleton and an incomplete synthetic pair. All 14 main pairs were complete. |
| S08 · Resource accounting | Active CPU includes waiting for the source clock and renewal. | Disclosed overhead, reported both orders and identical one-stage control, kept snapshot and peak separate. Shallow CPU direction varied. |
| S09 · Optimization skeptic | Counting processes cannot establish that serialization disappeared. | Instrumented the first real replacement separately. JSON decode/encode calls fell from 4/8 to 1/2. |
| S10 · Launch UX | A failed transform could go unnoticed while readers stayed open. | Report host range immediately in the launcher. Tested exit 0 and exit 3 with reader processes alive. An exit warning does not detect a hang. |
| S11 · Storage domain | Block rounding could be mistaken for measured usage. | Label estimates, document assumptions and test zero, block boundaries, overflow, UTF-8, missing inputs and specific first-cut costs. |
| S12 · Trust | Reading only mapper warnings could hide local authority of other modules. | Report module paths and input boundaries before launch, including the full upstream feed. Stop controls future deliveries only. |
| S13 · Deterministic QA | Status heartbeats can have independent timestamps. The driver acknowledged before writing. | Compare timestamps on live data only. Command acknowledgment now follows publication. The duplicate test checks continued withdrawal, without proving which duplicate a coalescing reader processed. |
| S14 · Extension compatibility | An illustrative design contract reused a frozen name with different fields. | Gave the [design example](../../docs/kui-composition.md) a distinct name and required conversion. Tests reject mixed fields and use the original planner in both modes. |
| S15 · Experiment skeptic | The identical one-stage control showed large variation. | Reversed order and reported both p95s. Treat shallow timing as inconclusive. |
| S16 · Interaction design | The chart called estimates measured. | Generic total now says “with sizes.” Native node checks verified 4,096 B across two sized rows out of three before and after save and recall. |
| S17 · Architecture skeptic | Removing scheduling, JSON and file boundaries together confounds attribution. | Reinserted JSON in a single host in both orders. The timings do not identify JSON as the dominant cost. Slow individual mapper behavior under burst load remains open. |
| S18 · Scheduling and retention | One stalled mapper stops its siblings and lease renewal. | Suspended the segment twice, paused upstream, observed downstream expiry, resumed into stopped state and then restored fresh rows. Two footprint snapshots of 6.58 and 6.61 MiB are insufficient for a leak or long-term stability claim. |
| S19 · Operations | Per-child grace periods made cleanup proportional to the number of stalled children. | Use a common two-second deadline. Three suspended runners were gone in 2.23 and 2.24 seconds in the two modes. Existing workspace reopen tests passed. |
| S20 · Product decision | Headless results cannot justify a universal default. | Sharing is opt-in. No input-to-paint, automatic recovery, isolated scheduling or general speedup claim. |

## Verification

- [Allocation checks](allocation_test.lua), [native parity and instrumentation](shared_test.py), [live interactive boundary and suspension](shared_route.py) passed. Fault-injection warnings from duplicate keys, bad formatters and excessive ancestry are expected.
- The six original Lua checks and native suites `check.py`, `trial.py`, `faults.py` and `transform_test.py` passed (15 + 46 + 9 + 12 native cases). The concurrent, native and polling flows, helper replacement, launcher and native delivery fault suites also passed. Commands are in the [previous ledger](NATIVE-REVIEW.md).
- Both release modes produced all four requested screenshots. Chart totals and rows matched by inspection. The live provider timestamps differed between launches. The planner screenshots matched byte for byte.
- Both measured sweeps, the two burst comparisons and both orders of the extra codec control completed. See [the report](SHARED.md) for the exact commands, raw observations and caveats.

No outstanding reviewer request blocks this opt-in trial. The most consequential open question is whether actual pointer-to-paint latency stays responsive with expensive or misbehaving transforms. The suspension test needed external resume. It establishes neither runtime supervision nor recovery from a native crash.
