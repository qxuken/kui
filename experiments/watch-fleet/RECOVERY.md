# Replacing the registrar while readers are away

**Decision.** Keep incident recovery outside the watch protocol. Give each device an independent way to learn the two current server certificates. Keep its most recent observation across restarts. On a planned registrar change, let active watches continue. On an incident, explicitly cut old watches, replace both keys and require fresh admission. A short interruption is the intended outcome.

This is an opt-in headless trial after [rolling credentials](ROTATION.md). A registrar is the service that pairs devices and issues watch leases. The issuer is the TLS endpoint for watch data. Those two keys and a separate registry writer key are generated on the Ubuntu server. The witness lives on the Mac and has its own TLS identity and disk. Alice and the witness share a Mac user account. They have separate role directories and share that trust boundary. Bob runs in its ARM64 Linux guest. The server runs in an x86-64 Linux guest on Unraid. That gives us three OS clocks on two physical machines. Client TLS offsets are +14 and −11 hours.

## Try it

Use the [fleet setup](README.md) for the release cross-build, private addresses and pinned SSH aliases. From the checkout root, the first three commands run entirely locally. For the LAN command set SERVER_IP to the server guest address and MAC_IP to the reachable private address on the controller.

```sh
cargo build --locked --release --target-dir target -p kui-watch-fleet
cargo test --locked -p kui-watch-fleet
python3 -B experiments/watch-fleet/recover.py --link 2 --faults

cargo zigbuild --locked --release --target-dir target -p kui-watch-fleet \
  --target x86_64-unknown-linux-musl --target aarch64-unknown-linux-musl
python3 -B experiments/watch-fleet/recover.py --link 2 --faults \
  --ssh "$SSH_CONFIG" --ip "$SERVER_IP" --witness-ip "$MAC_IP"
```

Use a dedicated trusted lab. The controller provisions role directories over local execution and pinned SSH. All measured watch, pairing, lease and witness traffic runs directly over TCP with TLS 1.3. The default base is 43965. The server binds base through base+2. The witness takes base+2 as an address argument and binds base+3 for observation and base+4 for commit on the controller. Choose a free contiguous block with `--port`. Both readers need all three server ports. Both guests must reach the controller’s observation port. The registry also needs its commit port. No SSH forwarding is used. Each run provisions a fresh fleet with two slots. Reader and registry processes have a 180-second run cap. Drain stdout and keep stdin open. The witness stops on one input byte or EOF.

`--faults` keeps Bob offline past a full 16-second watch lease and adds an outage, a failed commit and two queued emergencies. Expect one connection-refused error from the registry in this mode. The controller verifies its exit and restarts it. This fault test requires an immediate TCP refusal when the witness is stopped. A firewall that silently drops connections exercises a different timing case. Require the final PASS. After an interruption, check the temporary paths printed at startup on each machine. Normal cleanup removes role directories. Private keys are plaintext in private files. Remove the disposable role directories after use, including local.pk8, invitations, authority.json, authority.next and any original, prepared, before and good snapshots. The retained reports include synthetic meter readings and timings. Test snapshots include private keys and stay on their original host. The controller briefly handles invitations. Never reuse this setup for real accounts.

## What the witness knows

The initial provisioning step pins the witness on all three roles, pins the registry writer on the witness and copies one public genesis record to it. Missing witness state cannot be recreated from the registry during normal startup. One witness serves one registry. There is no discovery, quorum, TOFU or automatic migration from the earlier experiment.

| Endpoint | Client requirements | Response or effect |
| --- | --- | --- |
| `kui-observe/1` | Any reader with network access | Latest public checkpoint |
| `kui-commit/1` | Pinned writer | Atomically advance one step from a matching digest |
| `kui-pair/1` | Invitation and device public certificate | Idempotent binding |
| `kui-lease/1` | Enrolled device via mTLS | Ephemeral watch admission |
| `kui-watch/2-mtls` | Ephemeral device identity | Existing multiplexed data protocol |

[Control transport](src/rotation/wire.rs) uses rustls and separate ALPNs. Readers check the exact server certificate before writing application data. The writer and lease channels also authenticate the client. Pair uses server-only authentication and a bearer invitation with a public leaf in the request. The device first proves possession of the key at lease issuance. See [TLS 1.3 certificate authentication](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.4). Each control exchange takes a fresh TLS connection with one length-prefixed MessagePack request and reply, each limited to 4096 body bytes. Public observation exposes rotation and activity metadata to anyone on the network. The public record contains the registry sequence, registrar generation and certificate, issuer epoch and certificate, emergency count and a SHA-256 commitment to the exact private registry bytes. No roster or private key is sent to the witness. Reformatting the registry changes that commitment.

The [reader](src/rotation/mod.rs) fetches a checkpoint before pairing or renewal and persists it in observed.json before contacting the registrar. It pins the registrar from that checkpoint and checks the returned issuer certificate and epoch against the same checkpoint. A mismatch retries. A lower checkpoint sequence or a different checkpoint at the saved sequence closes both pools and stops renewal. A separate current.json remembers issuer identity, epoch and source count. It cannot detect new meanings assigned to the same number of sources. Missing files initialize on first use. An unreadable file prevents a fresh pool and causes retries. After a terminal conflict the process stays alive with renewal stopped until restart. On a higher emergency count the event loop clears both pools at its next fence check, even if the following issuance stalls. Its meter revision floor is in memory only, scoped by a random publisher instance that changes on registry process restart independently of the issuer epoch.

An offline device may skip many commits. [Head::follows](src/rotation/recovery.rs) assumes freshly generated keys without reuse. Each emergency advances both counters. Each remaining registrar or issuer advance consumes a separate step. Remaining steps may change device state only. This check rejects impossible jumps. It does **not** prove ancestry across skipped records.

## Registry recovery

The [single writer](src/rotation/server.rs) persists authority.next with the preceding digest, obtains a durable compare-and-set at the witness, then renames the candidate over authority.json and syncs its directory. It refreshes TLS configurations and acknowledges the operator after local promotion. Each new binding and committed revocation advances the sequence even when both key versions stay fixed. Lease issue and meter updates stay in memory. Witness persistence is synchronous and serialized. Registry persistence runs off the watch event loop.

| At protected startup | Action |
| --- | --- |
| Registry matches, no pending file | Start serving |
| Pending matches the witness | Finish local promotion |
| Registry matches and pending names that predecessor | Retry the one-step commit, then promote |
| Mismatch, missing or unreadable required state, or no witness | Refuse service and investigate |

These rules assume an intact, trusted candidate, valid registry files and one active writer. The pinned owner must match. The registry expires 840 seconds after provisioning. At startup the server wall clock must have reached the last recorded write time and be within the allowed lifetime. A running registry also checks for clock discontinuity. An interrupted commit is indeterminate until reconciled. In particular, automatic retry can complete a prepared operator change even if the operator never got its acknowledgement. There is no general backup inside a digest. The harness restores the matching saved bytes from a known-good copy. If those bytes are lost, this trial stops. It tests process exits and restored files, with no power-loss guarantee.

`registrar` replaces only the control key. Calls still in flight on superseded control configurations receive a retry indication if dispatched later. Established watch gates remain open. `recover` fences admission and drains all old lease gates at command dequeue, then advances both keys. The fence count covers overlapping commands. Operator commands are FIFO and a waiting command can delay dequeue. The local fenced event records gate closure, before durable acknowledgement. Already delivered bytes cannot be recalled. Already admitted pair changes may complete. All previously bound devices are assumed trustworthy, and an identical pairing retry can still confirm a binding. Unused invitations cannot create new bindings after recovery. Replacement invitations and roster repair remain future work.

**Threat boundary.** The incident is an operator drill for suspected disclosure of the registrar key alone. No key is stolen or used to impersonate a party. The writer key is separate but lives on the same machine as the registrar. Trust in the host, writer, witness, device keys, roster, provisioning and local storage is assumed. A host compromise, malicious writer, compromised witness, split brain or witness key replacement needs a different recovery procedure. The registry checks on startup and commit. Clients check at renewal. No simultaneous global cutoff is promised.

If registry and witness are both restored to the same older state, the server can start within those validity limits. Bob can still refuse that state if he kept a later observation. He cannot protect another reader automatically. If nobody remembers the missing change, the restored state may be indistinguishable from an uneventful history. Even a client with an older observation can accept a plausible higher version on a divergent history. A stronger design would need independently retained history and consistency proofs or a different trust assumption.

## Measurements

Results below are selected controller reports from release runs. See [review and verification](RECOVERY-REVIEW.md).

All durations are milliseconds. Planned ACK and emergency ACK run from operator send to the controller receiving confirmation. Clear starts at emergency send and ends when the controller receives Alice’s gap. Gap is the interval on Alice’s own clock between clearing the meters and switching to the fresh set. Progress is the longest interval between advances of each Alice meter from its first sample through the first clear, including the time from its last advance to that clear. Bob offline runs from the controller after closing his process to just before restarting it. Bob return runs from his new reader’s internal origin to its first visible set. These measure headless events. They exclude rendering and Bob’s SSH process startup from his return time.

| Run | Planned ACK | Progress A / B | Clear | Emergency ACK | Alice gap | Bob offline | Bob return |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [LAN 0](traces/recovery/lan-0.txt) | 2069 | 187 / 187 | 26 | 3608 | 3945 | 11002 | 97 |
| [LAN 1](traces/recovery/lan-1.txt) | 3282 | 128 / 117 | 56 | 3078 | 3286 | 9054 | 290 |
| [LAN 2](traces/recovery/lan-2.txt) | 5912 | 278 / 280 | 114 | 4083 | 5082 | 13058 | 712 |
| [LAN 2 extended](traces/recovery/lan-long.txt) | 2756 | 276 / 277 | 91 | 2915 | 4228 | 17010 | 768 |
| [Local 2](traces/recovery/local.txt) | 255 | 272 / 274 | 115 | 274 | 762 | 17005 | 705 |

The first three reports predate mode labels and the enforced 17-second offline pause. LAN 0 and 1 used the default path. LAN 2 also tested outage and overlapping emergencies. These were development runs before final cleanup and the typed recovery transition. LAN 2 extended and Local 2 use the final fault harness. Reports omit build messages and temporary paths. They list events selected by the checker in assertion order, which can differ from emission order. The checker uses per-process event histories for order-sensitive assertions. The progress maxima are calculated before discarding full sample histories.

The [same simulator](../../crates/kui-cli/src/simulator.rs) shapes application frames. Profile 0 is unshaped. Profiles 1 and 2 use 40 ± 10 ms at 5 Mbps and 100 ± 35 ms at 256 kbps per direction respectively. A fresh lane per control frame repeats the first jitter draw, giving 40 or 77 ms of travel plus serialization. TLS handshakes, SSH, disk and scheduling are outside the shaper. There is no common bottleneck or injected packet loss. A stopped process models disconnection. Single runs give examples, with too much setup and storage variability to rank profiles by commit time.

**What changed for users.** The planned handoff required a fresh lease from the new registrar, matched by serial. Neither meter disappeared. Emergency intentionally caused one gap. In a [local development baseline](traces/recovery/local-before.txt) the reader waited for scheduled renewal and saw a 5650 ms gap. With early renewal after visible loss the local example took 762 ms. The harness evolved between trials, so this is an illustration, not an isolated speedup measurement. LAN gaps still lasted seconds. The timings do not separate disk, transport and retries. On returning from offline, Bob went directly from registrar 1 to 3 and issuer 1 to 2 without another invitation. The extra cost for a returning reader is one fresh witness exchange before the existing lease exchange and watch admission.

**Fault evidence.** Checkpoint 6 reached the witness before an injected exit with the old registry still in place. Restart promoted the prepared file. Alice’s revocation advanced the sequence to 7 with unchanged key versions. Restoring either side alone failed startup. Restoring both to 6 allowed startup but Bob refused the lower checkpoint and retained his saved observation. Restoring matching current files preserved Alice’s denial and Bob’s access. Bob’s refusal protects his reader alone. A stale reader with observation 5 sees 6 as forward progress. A joint restore can therefore undo a revocation for readers lacking newer evidence. The [observation test](src/rotation/recovery.rs) demonstrates that limitation on checkpoint metadata. The LAN drill tests Alice’s actual denial only after the latest files are restored. Restart a terminally blocked reader after repairing the stores.

In the extended LAN run, Bob had fresh data 768 ms after reader initialization despite being offline for 17.01 s, longer than the entire lease. In a separate phase he remained live for 15,424 ms from first switch until clear and logged 18 retries over the outage and return. The extended outage stops the witness while the registry continues serving. A failed renewal leaves the old watch usable within its lease. The reader clears on loss, retries and resumes after restoration. A subsequent registry write with the witness down exits with a prepared candidate. Another startup while down must leave that file unchanged. Restoring the witness and restarting the registry completes checkpoint 8. Two overlapping emergencies then advance it to 10.

**Cost and limit.** A normal successful renewal schedules another attempt after 5.3 seconds. The watch lease is at most 16 seconds. The reader has one renewal job and a 750 ms retry delay, plus an early attempt on visible loss. A stalled connection can take 3 seconds connecting and 12 more on the socket. Even a shorter outage than a full lease can cause a gap. This retry policy was tested with two readers only. Witness disk stalls can delay all observations, and logging requires a draining controller. There are eight control workers per listener pair with one slot reserved from unauthenticated-port traffic. Before wider use, measure coalesced observations, jittered retries, failure isolation and recovery under independently delayed storage. Keep the watch transport independent of those experiments.
