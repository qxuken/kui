# Three-machine watch experiment

See [automatic enrollment and rolling credentials](ROTATION.md) and [registrar rotation and recovery](RECOVERY.md) for the follow-ups. This page describes the original operator-driven baseline.

This is a private-LAN experiment for synthetic meters. The existing desktop preview remains loopback-only. The host here embeds the [same Rust mux](../../crates/kui-cli/src/modules/watch/mux.rs), [simulator](../../crates/kui-cli/src/simulator.rs) and [Lua reader](../pulse/session.lua) with a small headless event loop. [Locally compiled app code](fleet.lua) publishes two counters, checks the eight-byte payloads and reports state changes. No desktop renderer, remote Lua, SSH tunnel or public endpoint is involved.

## Run from the checkout

On macOS or Linux with Python 3.10+, a native C compiler and the repository's pinned Rust toolchain, start with three processes on one machine.

```sh
cargo build --locked --target-dir target --release -p kui-watch-fleet
cargo test --locked -p kui-watch-fleet
python3 -B experiments/watch-fleet/check.py --link 2
python3 -B experiments/watch-fleet/check.py --expiry
KUI_LAB_SLOW_DISK=1 python3 -B experiments/watch-fleet/check.py
```

For three OS instances, the controller runs Alice. Provide two Linux guests and an SSH config with aliases `kui-server` and `kui-bob`. Use dedicated unprivileged accounts with independently verified and pinned SSH host keys, batch authentication and an executable, writable /tmp. Use trusted hosts and a trusted network. Keep the port restricted to intended hosts. The address check is on the bind address. Guest shells must emit no unsolicited stdout, and uname -m must report x86_64 or aarch64. Both clients must reach the issuer at its own RFC 1918 IPv4 address on TCP 43965. Set SERVER_IP and SSH_CONFIG accordingly. Build the native binary above and the Linux targets matching the guests. Here we used cargo-zigbuild with Zig installed. Rebuild the native and guest binaries together from the same checkout after code changes. The checker selects existing binaries by architecture and does not compare build IDs.

```sh
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
cargo zigbuild --locked --target-dir target --release -p kui-watch-fleet --target x86_64-unknown-linux-musl --target aarch64-unknown-linux-musl
python3 -B experiments/watch-fleet/check.py --ssh "$SSH_CONFIG" --ip "$SERVER_IP" --link 2
```

[The controller](check.py) creates fresh directories and copies the binaries, runs init locally on each owner and distributes only **public** DER pins through SSH. The supervisor uses stdin for commands and continuously drains stdout. Closing stdin ends the run. A host stops accepting commands after 180 seconds. A pending write can delay shutdown. The controller removes its own temporary directories on normal teardown. On controller death or SSH loss, use the printed role paths to check for leftover hosts and private files. No long-lived application enrollment is installed by the test. Expect a final PASS. Set TRACE=1 for event logs. The app automatically approves both reads and prints synthetic meter samples. The controller retains reports in memory. Clearing reader state cannot erase logs. No interactive consent or rendered UI was exercised.

## What survives

The [issuer registry](src/state.rs) snapshots its own leaf, three pre-authorized public leaves, absolute expirations and Alice's stage. Alice gets both sources for 60 seconds (four in the expiry check). Bob gets source one for 840 seconds. Alice’s pre-generated successor has no access until the operator rotates while the original is valid. Its deadline for both sources is 120 seconds from writer validation. Storage latency consumes part of that budget. The new reader opens a fresh pool. Keys and a single staged replacement persist across application restarts. Each run starts from scratch. Source counters and credits reset on restart. Readers reacquire a fresh sample. No meter snapshot, UI state or missed events survive.

The issuer locks its dedicated owner-only directory. It writes a private temporary file, syncs it, renames it and syncs the directory. A failed write stops the host. An uncertain result requires checking the persisted state after restart. Local keys are plaintext in private files. If interrupted between the two initial identity files, provision a fresh directory. Copied peer inputs alice.der, next.der and bob.der are only used at enrollment. The issuer rechecks local.der at restart and readers reload server.der at launch. Source positions are defined in code. Use one build and re-enroll if the mapping changes.

A single background writer serializes policy changes while the app continues publishing. Renewal keeps the old identity active until cutover or expiry. A queued revoke waits for prior work. When dequeued it stops that certificate in memory immediately. **Only the applied acknowledgement promises durable revocation.** Before that acknowledgement a crash can still restore access. A repeated revoke of an already revoked session is harmless. Bytes already delivered cannot be recalled. A partition can delay notice until the reader lease lapses.

## Wire and time

- The Rust host explicitly chooses TLS 1.3 with ALPN `kui-watch/2-mtls`. It retains KM01 framing, fragmentation and per-reader credit. The runner's /1 modes have separate ALPNs. No downgrade. The private constructor accepts an explicit loopback or private IPv4 socket. There is no discovery, public CA flow or bind-all option.
- Both endpoints use rustls certificate validation and compare the exact enrolled peer leaf before exchanging watch data. The shared verification name `localhost` is fixed on these lab certificates. Identity comes from out-of-band pins. Client leaf pin checking of the server follows the TLS handshake. TLS resumption is disabled. The enrolled client leaf selects the subset. The legacy field named `secret` is a public selector here. In /2 only, Open encodes zero for scope expiry. The issuer fills its own deadline and matches the remaining scope. The shortest grant in a peer's subset caps its entire session.
- Only the issuer interprets persisted Unix expirations. It derives local suspend-aware deadlines on startup. Admission sends remaining milliseconds. The reader starts its budget **before** connecting, subtracts 1% plus 10 ms for clock-rate error and timer precision, and caps it by its local approval. This can end a session early. Each credit also has a five-second freshness lease. Simulated wall offsets of +14 h and −11 h affect the clients' rustls time providers. OS clocks stay untouched. The test keys' broad certificate validity window permits these offsets. Arbitrarily wrong certificate clocks can fail TLS.
- The issuer checks its clock against the last saved timestamp and samples runtime wall/steady divergence on host ticks and transitions. A difference over one second stops the host when observed. Restart assumes trusted time and storage. A clock setback within the uncheckpointed interval can extend a lease. Restoring an old registry can revive access. The experiment has no rollback witness, remote key recovery, automatic renewal service, multi-issuer consensus or protection from a compromised local user.

## What the check proves

It reads both sources as Alice, checks Bob never decodes source two and confirms a staged identity cannot yet read. It disconnects live sockets, waits for new generations, renews, verifies fresh Bob data above the server's commit-time sample without a generation change, exits the server abruptly and checks the exact saved expiry after restart. It tries the retired key, restarts the renewed client, revokes during active delivery and repeats the crash. Both Alice credentials must be denied while Bob reconnects. The crash command exits the process with code 86 after an acknowledged transition. Disk loss, power cuts, torn writes and VM restoration are outside this result.

The local expiry variant stalls connected sockets with a short session, checks that Bob holds an unchanged reading, both Alice streams clear at the local limit and a new attempt after restart fails. The slow-disk variant adds 2.6 seconds before each transition write, checks progress during each delay and verifies that both Alice watches clear before durable acknowledgement.

See [measurements](RESULTS.md) and [review decisions](REVIEW.md).
