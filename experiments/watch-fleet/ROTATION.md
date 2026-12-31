# Renewing a live watch

**Result.** On a trusted LAN, two headless Kui readers enrolled automatically from invitations. Alice held two visible meters through two issuer key changes and a lost renewal response. Bob stopped his reader, missed both changes and rejoined with his original device key after his watch lease expired. The issuer is the self-signed mTLS watch server. Its actual TLS keypair and leaf change. A separate, pinned enrollment service stays stable. Replacing that last trust anchor remains a separate problem.

## Reproduce

Build the native host and, for the LAN run, both guest targets together as in [setup](README.md). Use synthetic data, a trusted operator and the same checkout for every role. The LAN test needs ports 43965 through 43967 reachable on the issuer's private IPv4 address. Restrict all three ports to the participating machines. Stop any conflicting lab run first. The ordinary desktop runner stays on loopback.

```sh
cargo build --locked --release --target-dir target -p kui-watch-fleet
cargo test --locked -p kui-watch-fleet
python3 -B experiments/watch-fleet/rotate.py --link 2
KUI_LAB_SLOW_DISK=1 python3 -B experiments/watch-fleet/rotate.py --restart
python3 -B experiments/watch-fleet/rotate.py --ssh "$SSH_CONFIG" --ip "$SERVER_IP" --link 2
```

The last command assumes the cross-build and pinned SSH aliases in setup. Choose link 0, 1 or 2. Use `--port` for another contiguous three-port block. The checker stops roles and removes scratch directories on orderly completion. If provisioning fails, check the printed paths and start in fresh directories. After an interruption check both local and guest scratch paths. Role directories contain plaintext private keys in local.pk8 and authority.json. The controller handles bearer invitations. The checker prints selected readings by default and TRACE=1 adds event logs. Each auto host has a 180-second run limit, separate from the registry lifetime. Use an open stdin and drain stdout if driving the host directly.

## What has authority

| Lifetime | Who holds what | Failure boundary |
| --- | --- | --- |
| Initial pairing | Operator distributes a 32-byte random invitation and the registrar's public pin to each assigned device. The device generates its private key locally. | A ticket is a bearer credential until used. Whoever pairs first gets its fixed source assignment. Protect the provisioning path. |
| Device enrollment | The issuer stores the invitation digest and the device public leaf. An identical pairing retry is idempotent. Using the ticket with a different leaf fails. | This identifies a device. The harness pre-approves its reads. No person, interactive consent, delegation or OS key store is modeled. |
| Authority | A private registry records the fixed registrar pin, two device slots, revocation, watch issuer key and epoch. The run has a hard 840-second authorization horizon from setup. | The operator trusts the server's clock and storage and the fixed slot mapping. The lab grants Alice meters 1 and 2 and Bob meter 1. Re-provision if mappings change. |
| Watch | A client generates a new key for each issuance attempt. A successful registration admits that leaf for at most 16 seconds, capped by authority expiry. | Up to four unexpired leases per device can overlap. A lost response can consume a slot. No watch credential extends the authority horizon. |

The [controller](rotate.py) copies invitations over the trusted provisioning path. No device or watch private key leaves its machine. The client deletes the local invitation after a successful response. The registrar keeps device enrollment across process restarts, so an offline device can present its key again without intermediate key updates. The client stores the latest accepted issuer epoch, leaf and source count. Lower epochs, inconsistent leaf changes and changes in source count stop renewal. The pin check does not detect a different mapping with the same source count. This does not protect against rollback of both parties, arbitrary changes in source meaning or compromise of the registrar.

### Three connections

1. **Pair**, base + 1, TLS 1.3 with pinned server and ALPN `kui-pair/1`. Pair a ticket with the local device leaf. The reply follows the durable commit. Possession of the device private key is required at the next step.
2. **Issue**, base + 2, TLS 1.3 with mutual authentication and ALPN `kui-lease/1`. A device submits a fresh watch leaf. The service checks the exact device leaf against current enrollment and replies with the current issuer pin, epoch, permitted source count, publisher instance and a process-local diagnostic serial. A revoked device can finish the control handshake and get Denied. The [control codec](src/rotation/wire.rs) uses one length-prefixed MessagePack exchange per connection, a 4096-byte body cap, eight concurrent handlers, a shared 12-second I/O deadline per connected socket and an eight-call queue. A timeout can leave the outcome of a write unknown.
3. **Watch**, base port. Reuse the [/2 mux](../../docs/watch-protocol.md) with the current exact server leaf and the issued watch identity. The issuer snapshots the TLS configuration and matching policy together at accept. Sessions already admitted or handshakes already accepted can continue on their existing identity within their deadline. Rotation replaces the issuer for future accepts. Outstanding watch leases stay eligible under the new issuer. Routine rotation assumes the old key has not been compromised.

The [issuer](src/rotation/server.rs) generates a new watch-server keypair on a nine-second timer in this test. The next interval begins after activation. A single background writer persists changes with a private temporary file, sync, rename and directory sync. Independent watch delivery and issuance continue while it writes. The operator's revoke command targets Alice only. It suspends issuance and zeroes all its live deadline gates when dequeued, including during another save. The durable decision can wait behind a pending write. Only the revoke acknowledgement promises recovery after restart. Until then a crash can undo suspension. Already delivered bytes, reports and cached copies cannot be recalled.

### Handoff

The [client](src/rotation/mod.rs) requests renewal 5.3 seconds after staging a key. A failed exchange gets a 750 ms retry delay. The [reader](rolling.lua) opens a second pool, receives fresh values and switches the visible set together once every required counter catches up. Bob also checks the other stream is denied. The previous group closes only after a successful handoff or loss of its authority or freshness. On actual loss the display clears. A per-process floor prevents a stale candidate from regressing counters within one publisher instance. A new random publisher instance is bound in the scope so a restart can reset counters after a gap.

This makes the **visible set** continuous in the measured runs. TLS sockets, registrations and credit counters change. There can be two data connections per device plus control traffic during renewal. Meter values need not come from the same sampling instant. Catch-up requires comparable application revisions. Production collections would need an explicit revision and incarnation contract, and event streams would need replay semantics. Failed or slow replacement, persistent timeouts and lease exhaustion can cause gaps. A gap alone is not permanent denial. Two pools can learn about revocation at different times, and a still-fresh candidate could briefly become visible after the first pool clears. The control denial closes both pools and stops renewal. The checker observed no return after the first clear in these runs. There is no hidden stale-display grace period.

## Release observations

Three OS instances on two physical hosts. The issuer ran in the x86-64 Ubuntu VM on Unraid, Alice on macOS and Bob in the Ubuntu ARM64 VM on the Mac. Client TLS wall offsets were +14 and −11 hours. The table gives one release sample per profile. All durations below are milliseconds. Each row links to its selected controller reports.

| Link | Alice first visible | Longest interval per meter | Bob offline | Bob return | Revoke to clear | Durable ACK |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [0](traces/rotation/lan-0.txt) | 2766 | 105 / 105 | 19027 | 71 | 25 | 2658 |
| [1](traces/rotation/lan-1.txt) | 4067 | 180 / 160 | 18338 | 298 | 46 | 3071 |
| [2](traces/rotation/lan-2.txt) | 3430 | 277 / 305 | 19783 | 528 | 123 | 3100 |

- A [separate link 2 repeat](traces/rotation/repeat.txt) started Bob on epoch 2 and resumed on 4 after 25,183 ms. Alice used seven pools with maximum intervals of 322 ms on both meters. Time to first visible set was 6379 ms for Alice and 8836 ms for Bob. Bob returned in 551 ms. This variability makes setup latency a priority for the next trial.
- All three tabulated runs recorded five visible Alice pools including the first, excluding unpromoted attempts, no pre-revoke gap, and Bob returning from epoch 1 to 3. A deliberately dropped issuance response caused EOF and retry. The checker requires two automatic rotations while Bob is stopped and eventual catch-up. It checks both source assignments, progress, revocation, and denial after an abrupt issuer exit and restart.
- First visible and return use reader-local time from app setup to a usable set. Initial pairing includes the issuer's durable write. SSH setup and process launch are excluded. The interval check uses advances on the reader clock reported to the controller by the time it sends revoke, then appends the reader's clearing timestamp. Updates in transit after command submission can make the last interval a conservative upper bound. A 1500 ms test ceiling detects a stalled stream. Bob offline spans process stop to relaunch request. Revocation timings are controller command send to observed clear and durable reply, including SSH and scheduling. These are headless observations. No frame rate or rendered latency was measured.
- The [simulator](../../crates/kui-cli/src/simulator.rs) shapes application writes. Link 1 uses 40 ± 10 ms and 5 Mbps, link 2 uses 100 ± 35 ms and 256 kbps. A new control connection starts a new deterministic lane in each direction, so its single write draws 40 or 77 ms respectively, plus serialization. Each mux connection has its own bandwidth. The simulator does not share a bottleneck between pools or shape TCP, TLS or SSH. Losing one response is application fault injection.
- In a [local delayed-write run](traces/rotation/slow.txt) with 2.6 seconds added to each save, the two maximum intervals were 278 and 280 ms. In the [local crash and queue test](traces/rotation/restart.txt) both running readers observed a real gap. Alice recovered in 2138 ms from the crash command. A queued rotate and revoke cleared her view in 186 ms, before the first write completed. The revoke ACK arrived after 5358 ms. A second restart retained the new epoch and denial.

Traces omit paths, credentials, some switch reports and most per-sample events. Lines appear in checker assertion order. Switch and sample fields are reader elapsed time, issuer epoch, diagnostic serial and the two readings. Zero in Bob's second position means denied. The checker uses the full in-memory histories for assertions. The earlier [manual trial](RESULTS.md) remains available. Its first-data metric covers one source without enrollment, so the two first-data columns measure different tasks.

## Decision

Keep the independent recovery credential, bounded overlap, explicit issuer generation and visible-set cutover as experiments. Before deployment, require a trustworthy invitation delivery and consent flow, revocation by selectable device, key protection and recovery, a registrar replacement procedure, rollback handling and per-client resource limits. Measure under a shared bottleneck and with rendered views before setting a renewal margin or promising continuity. See [review notes](ROTATION-REVIEW.md).
