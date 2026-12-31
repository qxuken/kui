# Three-machine release samples

Two physical hosts ran three OS instances. The issuer was an x86-64 Ubuntu 24.04 VM on Unraid. Alice ran on macOS (M3 Pro). Bob ran in an ARM64 Ubuntu 24.04 VM with its own kernel on the Mac, using QEMU user networking. Both readers connected directly to the issuer over LAN TCP. SSH handled operator commands and reports. All three ran the headless release binary from this checkout.

These are individual successful runs with real scheduler, disk and network variation. They are useful for checking behavior. Do not treat one sample per profile as a percentile, a throughput comparison or a latency bound. Pair columns show Alice / Bob. All timings are milliseconds.

| Simulator | First live | Drop to live | Both Alice streams clear | Durable revoke ACK |
| --- | ---: | ---: | ---: | ---: |
| [0, unshaped](traces/link-0.txt) | 17 / 16 | 975 / 976 | 27 | 2535 |
| [1, 40 ± 10 ms, 5 Mbps](traces/link-1.txt) | 97 / 98 | 1065 / 976 | 58 | 2227 |
| [2, 100 ± 35 ms, 256 kbps](traces/link-2.txt) | 178 / 181 | 1012 / 980 | 117 | 1988 |

- The existing simulator applies deterministic delay, jitter and bandwidth per connection and direction to application frames. TCP connection setup, TLS, admission and SSH are outside shaping. Drop closes sockets. Stall keeps a silent socket. There was no packet-level loss injection.
- First live measures the first source from reader app setup on each local steady clock. It includes pool creation, TLS and first application delivery, excluding process launch. The other columns measure controller send to observed report, including command polling, SSH, buffering and scheduling. Drop includes randomized reader backoff. Clear uses the later of the two denial reports with no retained Lua value. ACK includes the durable write. Clocks on different machines are never subtracted.
- On profile 2 the starting steady readings were 1,158,358 ms on the issuer, 146,686,803 on Alice and 1,243,360 on Bob. TLS clock offsets were +50,400 and −39,600 seconds. The saved renewal deadline remained 1798733029209 Unix ms across issuer restart. Bob advanced past both commit watermarks without a generation change at either cutover.
- In the [local silence run](traces/expiry.txt) the reader's cutoff was 3918 ms and the first denial appeared at 3921 ms. The [local slow-disk run](traces/slow.txt) cleared both streams in 113 ms and acknowledged in 2654 ms. It also checked for at least two distinct Bob values in a window 0.5–2.5 seconds after each command was sent. The controller didn’t timestamp the start of the actual disk work.

**Why the writer is separate.** In a [traced reproduction](traces/before.txt), the synchronous LAN rotation blocked the app loop for longer than the two-second publisher freshness lease. The trace stopped at sample 61 and both readers withdrew. Moving storage off the publisher loop kept samples moving. A subsequent run still took 3094 ms to clear Alice’s first stream because revocation waited for disk. Cutting live access when the operator command is dequeued fixed that wait. Until the durable ACK, a crash can still lose the decision.

Traces contain selected reports printed by the checker. Paths and IPs are removed. They are in assertion order and may omit intermediate events. In the final runs, reader fields are stream, status, elapsed ms, counter or zero, generation, local session limit relative to origin, and cumulative decode attempts. Ready fields are local origin, TLS offset in seconds, link and issuer-side Alice expiry or zero. The checker evaluates the full event history in memory where needed. Follow the [run instructions](README.md) to reproduce.
