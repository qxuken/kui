# Registrar recovery review record

Scope is the private [registrar trial](RECOVERY.md). Twenty distinct reviewer agents examined successive drafts in batches of up to three. They did read-only reviews. The implementing agent ran the release workloads and checks below. Rows identify the question, resolution and recheck. Some reviewers shared findings. This is a record of engineering checks, with no external security certification.

| Hat | Finding or question | Resolution and recheck |
| --- | --- | --- |
| 01 Checkpoint invariants | Can an offline jump imply too many rotations? | Bound distinct steps after subtracting emergencies. Rechecked by enumeration over spans 1 through 12 and Rust cases for repeats, forks and jumps. |
| 02 TLS integration | The first draft used a moved connection. Keep the four ALPNs distinct. | Check the owned connection and share Request::channel. Peer review checked channel mapping and stale-call handling. The release runs use all four. |
| 03 Concurrency | Unbounded stop input, worker starvation, blocking witness storage. | One input byte stops the witness. Reserve one worker from observation traffic. Reviewed limits explicitly allow serialized sync and require drained stdout. |
| 04 Crash consistency | A name visible on restart can precede a directory sync. | Sync the locked role directory before trusting its contents. Rechecked process-crash scope. No power-failure claim. |
| 05 Incident response | A second queued recovery could lose its fence on the first completion. | Count dequeued fences and log after closing gates. Rechecked count and log placement. Extended trial observes two fences and both completions. Pending pair cutoff is documented. |
| 06 Offline reader | Learning an emergency must clear a staged pool even if issuance stalls. | Publish the emergency count to the event loop before further blocking work. Reject legacy mode in protected directories. Rechecked reset path, with the expiry flag test isolated under 12. |
| 07 Benchmark methods | Cross-process timestamps can attribute an old switch to rotation. | Match post-ACK issuance serial and epoch, check observation order, compute gap on Alice’s clock. Rechecked under 07, 08 and 12. |
| 08 Test oracles | Identical restart messages could mask the wrong crash point. | Check witness 6 before restart and compare old file bytes while pending exists. Check both single-store restores and Bob’s unchanged floor. Rechecked outage bound and reconnect scope. |
| 09 Availability | An idle outage proves little about a live lease. | Stop the witness while reading, check retry count, clear, recovery and failed write. Rechecked for immediate TCP refusal only. Fixed retry delay remains a two-client limitation. |
| 10 Compatibility | Legacy renewals should retain existing behavior. Test fixture accidentally reused a bound ticket. | Limit stale-config rejection to protected mode. Separate bound and unused ticket fixtures, update usage. Rechecked fixtures and ran legacy rotation and slow restart. |
| 11 Distributed consistency | A monotone snapshot cannot prove lineage. | Document trusted candidate, single writer, joint restore, lost history, unknown commit outcome and client-only detection. Rechecked both protocol and runbook. |
| 12 Reader lifecycle | Same-dispatch recovery could cause a redundant renewal. | Clear the loss flag on promotion. Rechecked the Lua fixture for floor preservation after reset, late events and expiry. |
| 13 Operator | Existing lab setup omitted inbound witness ports. | Added exact role and port maps, flags, expected error and cleanup instructions. Rechecked against CLI. |
| 14 Data stewardship | Public metadata, shared Mac account, private rollback snapshots. | Disclose who sees which data. Remove test copies as soon as comparisons finish and document interruption cleanup. Rechecked harness. |
| 15 Rust maintainer | Recovery assumed an implicit prior fence and duplicated protocol mappings. | Require the fence and use typed transitions plus one channel mapping. Rechecked both endpoints. |
| 16 Protocol editor | Device proof, scope count and pairing retries needed precise wording. | Clarify possession proof at lease issuance and which changes increment sequence. Rechecked book and distinction between terminal renewal and process exit. |
| 17 Trust assumptions | Missing local state and the registry lifetime constrain detection. | Record first use, unreadable files, reader lifetime and clock checks. Rechecked assumptions, then corrected terminal wording under 16. |
| 18 Release engineer | Show useful data after failed renewal and try restarting without the witness. | Require fresh sample, preserved prepared bytes, explicit refusal and final run labels. Rechecked extended harness and noted firewall timing assumption. |
| 19 Measurement auditor | Earlier baseline lacked a retained trace. | Added the development report, clarified frame jitter and timing boundaries. Rechecked all five rows against the saved summaries and reader timestamps. |
| 20 Product owner | Bob’s refusal could be mistaken for protection of every user. | Added a stale-reader checkpoint counterexample and explained what joint rollback can undo. Rechecked book and scope. Testing the metadata rule avoids making an unsupported access claim. |

## Verification

- `cargo test --locked -p kui-watch-fleet` passed 30 tests. Checks included idempotent binding, retirement of unused tickets, offline counter jumps, the stale-observation counterexample and Lua handoff.
- `cargo clippy --locked -p kui-watch-fleet --all-targets -- -D warnings` and `cargo check --locked -p kui-watch-fleet --all-targets --target x86_64-pc-windows-msvc` passed. The Windows target is an unsupported-platform stub. Executed builds were macOS and Linux. Cross-linking emitted a deprecated optimization setting warning.
- `cargo test --locked -p kui-cli --features watch-preview --bin kui --test document` passed 146 tests with four ignored by the existing suites. The runner and fleet suites overlap.
- Ran both existing local rotation checks, including `KUI_LAB_SLOW_DISK=1` with `--restart`. Ran the existing watch chapter verifier and watch-mux headless checks. The new book paragraph points to a separately executed Python harness.
- See [measurements and trace links](RECOVERY.md#measurements) for the simulator profiles and fault drills. The extended LAN and local reports are the final harness with reader-clock outage bounds, overlap, missing-witness restart, interrupted promotion, both single-store rollbacks and a joint rollback. The Windows stub, documentation checks and local rotation checks are separate from LAN observations.

## Boundaries left open

No outstanding blocking finding for the two-device demonstration. Restoring every durable observation can erase evidence. Protecting the writer from host compromise, replacing the witness key, re-establishing a trusted roster, obtaining a missing registry backup, sustaining many readers, bounding retries under stalls and measuring actual rendered UI need other work. No production rollout is proposed.
