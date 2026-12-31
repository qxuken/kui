# Watch lab

**Decision from the KM01 experiment.** Keep multiplexing for groups of replaceable watches in the same trust domain. The clearest gain is memory. Small interactive values can also get through while a large transfer is running. The largest transfers pay for this. Keep the working KW02 path for comparison. These are private prototypes. Run both endpoints on the same host with the same build. Multiplexed clients require matching ALPN even in grant-only mode.

[Source](../../crates/kui-cli/src/modules/watch/mux.rs) · [Dashboard](dashboard.lua) · [Review](REVIEW.md) · [Prior trial](../gui-pipes/WATCH-PREVIEW.md)

## Try it

From the repository root, with a Rust toolchain on macOS or Linux, run the following commands. The measurements and native checks here ran on macOS.

```sh
cargo build --release --locked -p kui-cli --features watch-preview --target-dir target
target/release/kui run experiments/watch-mux --no-rename --size 1024x870
```

The default is `session`. One trusted app generates an ephemeral client identity and enrolls its certificate with the local publisher. Choose End session to clear the model and shut down both endpoints. Relaunch to generate a new identity. No account login or permanent key store is involved.

Eight independent synthetic feeds share one connection. Row 1 is 32 KiB. Row 2 starts slow. Resume it, stop and reopen another, revoke one and drop the connection. Watch the TLS count, model age, delay and sample numbers. A revoked row masks immediately here because this one demo controls both endpoints. The test times the actual reader denial separately. New grants require relaunch after 15 minutes.

```sh
target/release/kui run experiments/watch-mux --no-rename --size 1024x870 -- current 8 2 mixed
target/release/kui run experiments/watch-mux --no-rename --size 1024x870 -- mux 32 2 small
```

Arguments are mode (`session` for mutual TLS, `mux` for grant-only multiplexing, `current` for KW02), count (1–64), profile (0 local, 1 home, 2 poor) and workload. The separate socket demo has no shared drop button. Both run one Lua event loop, native publisher and viewer workers, real loopback TCP and TLS. No UI code crosses the connection.

## Paired measurements before mutual TLS

[32 release runs](results.jsonl) · [Harness](bench.py). Apple M3 Pro. Two six-second windows per configuration after 2.5 s warm-up, first current then mux, reversed on repeat. Each cell gives the range of the two observations, KW02 → KM01. Each ordinary feed publishes an independent 256-byte value about ten times a second. Slow holds one credit for 1.2 s. Mixed also replaces one ordinary feed with a 32 KiB value. Overload has two 131,008-byte values and six ordinary feeds. Latency and arrivals columns below cover **ordinary readers only**.

| Workload | Physical footprint MiB | CPU % one core | Delivered p95 ms | Worst reader age p95 ms | Arrivals in window |
|---|---:|---:|---:|---:|---:|
| Local 1 | 8.8–8.9 → 8.1–8.2 | 0.79–1.25 → 0.91–0.92 | 0.37–0.50 → 0.54–2.71 | 110 → 110 | 59–60 → 59–60 |
| Local 8 | 22.6 → 8.3 | 2.09–2.64 → 1.01–1.61 | 0.63–0.80 → 0.56–0.57 | 110 → 110 | 480 → 472–480 |
| Local 32 | 69.4–69.5 → 8.6 | 3.99–6.14 → 2.08–3.06 | 0.85–1.43 → 0.93–1.46 | 111 → 110 | 1,920 → 1,888–1,920 |
| Poor 8 | 22.6–22.7 → 8.3–8.4 | 1.97–2.07 → 2.12–2.31 | 231–240 → 222–225 | 435–477 → 431–434 | 195–201 → 200 |
| Poor 32 | 69.0–69.3 → 8.5–8.6 | 4.26–5.79 → 4.37 | 275–278 → 230–233 | 524–535 → 488–513 | 648–652 → 563–618 |
| Poor 8 slow | 22.6–22.7 → 8.3–8.4 | 2.42–2.43 → 1.94–2.02 | 242–249 → 216–224 | 446–458 → 428–432 | 172 → 171 |
| Poor 8 mixed | 23.2–23.3 → 8.3–8.5 | 0.68–0.90 → 1.61–3.08 | 1,181–1,218 → 229–231 | 2,317–2,344 → 433–434 | 24–25 → 142–143 |
| Poor 8 overload | 18.1–18.5 → 8.4 | 0.73–1.28 → 1.36–1.60 | no arrivals → 227–233 | mostly missing → 476–482 | 0 → 133–134 |

- **Large values arrived later.** In mixed, the large reader got 3–4 → 3 arrivals. Its maximum delivered delay rose from 1.15–1.25 s to 1.58–1.61 s. Its sampled p95 age rose from about 2.3 to 3.1–3.2 s. Slow alone got four arrivals per run in both versions. Tiny samples cannot establish tails.
- **Freshness and throughput differ.** At 32 poor, the least served ordinary reader got 20 → 17 and 20 → 19 arrivals. At mixed, that minimum rose from 4 to 23 in both pairs. Every mux run used exactly one accepted TLS connection. One watch often needs neither the machinery nor the scheduling cost.
- **Both fail under overload.** Two maximum values take at least 8.19 s on the poor link before overhead. No large reader completed a new in-window publication before cutoff. All four runs show two opens per large reader. Current retained some warm-up values but ordinary readers lacked a value at 627 of 672 and 660 of 672 sample points. Mux had zero ordinary gaps. A five-second lease cannot guarantee completion. Try admission by declared size, smaller projections or separate bulk delivery before lengthening every lease.

### What the numbers measure

The benchmark compares complete implementations. KW02 requires one listener and certificate per distinct source, two TLS connections per watch and dedicated threads. KM01 has a single issuer, one connection per active pool and two async runtimes. The memory comparison includes both endpoints, Lua and all those resources. It cannot isolate the effect of a frame header or predict multi-process savings. CPU is process CPU delta divided by wall time. Memory is median Darwin physical footprint sampled every ~200 ms over the first ~5.7 s of each window. Raw RSS is recorded too. Output encoding is excluded. Fixed-window sample arrays grow with duration.

Both use the existing simulator with one serialization budget each way, 256 kbps and 100 ± 35 ms per direction on poor. Charge framed plaintext. KW02 schedules an entire reply on arrival. KM01 schedules fragments before writing, recovering up to 2 ms of pacing skew. Fragmentation changes the deterministic jitter sequence. Future reservations can outlast a stopped KW02 socket. A new KM01 socket starts fresh. TLS setup, TCP headers, kernel congestion and packet loss are outside this model.

Delay spans publication through Lua acceptance, pooled over completed replacements. Exclude pre-window publications and censor pending work at the end. Age samples the latest available value roughly every 50 ms on the publisher timer. This can align with publication. Missing values are counted separately. Timestamps use the same wall clock with a 20 ms drift check against elapsed monotonic time at the endpoints. Headless view is empty. No inference about paint, input or expensive callback isolation. Background work, including test activity, was possible. Ranges are exploratory. The grant-only matrix at the first milestone (211ff50) preceded final idle and socket timeout handling, review fixes and the optional session work. A discarded pilot had warm-up arrivals crossing the window.

## Recheck

Use Python 3.10 or newer, Lua 5.4 or newer and the repository's mdBook tool on PATH. Run commands from the repository root. The verifier builds both the preview and the book, executes the chapter listing as local Lua, checks the marker gate and compares the two ordinary-reader tables with the recorded data. Use only a trusted checkout.

```sh
cargo test --locked -p kui-cli --features watch-preview --bin kui --test document
(cd experiments/watch-mux && lua session_test.lua)
python3 -B experiments/watch-mux/verify.py
python3 -B experiments/watch-mux/check.py
python3 -B experiments/watch-mux/bench.py > /tmp/kui-watch-runs.jsonl
```

The last command uses Darwin process counters. The native check covers keyboard Stop and Open, buttons, a narrow window, a real server drop and a silent peer. The fault runs first release one delayed credit, hold the next through denial, reopen one sibling, require another to advance and stop a third. Every surviving watch must clear and receive a newer value with a fresh registration. The denied read must still fail on explicit retry. See [review](REVIEW.md) for results.

## Repeat with client authentication

[12 additional runs](session-results.jsonl) used the same 2.5 s warm-up, six-second window and poor link. Run `python3 -B experiments/watch-mux/bench.py --session` on macOS. Order was current, mux, session, then the reverse. Both multiplexed modes used one accepted connection each run. The table shows two measurements in chronological order per mode. Counts, latency and age refer to ordinary feeds. Every ordinary reader had a value at every age sample.

| Load | Mode | MiB | CPU % | Arrivals | Lowest count | p95 ms | Worst age p95 ms |
|---|---|---|---|---|---|---|---|
| 8 mixed | current | 23.27 / 23.30 | 0.83 / 1.13 | 28 / 20 | 4 / 3 | 1264 / 1229 | 2348 / 2332 |
| 8 mixed | mux | 8.42 / 8.52 | 0.82 / 2.60 | 139 / 142 | 22 / 22 | 223 / 226 | 452 / 456 |
| 8 mixed | session | 8.49 / 8.42 | 1.89 / 2.39 | 138 / 141 | 21 / 22 | 237 / 237 | 455 / 459 |
| 32 small | current | 69.31 / 69.32 | 5.40 / 4.08 | 651 / 647 | 20 / 20 | 286 / 275 | 526 / 525 |
| 32 small | mux | 8.55 / 8.49 | 5.04 / 3.28 | 571 / 563 | 17 / 17 | 236 / 233 | 520 / 520 |
| 32 small | session | 8.56 / 8.63 | 4.51 / 3.00 | 566 / 561 | 17 / 17 | 237 / 235 | 512 / 515 |

These are steady-state checks. They do not measure key creation or handshake overhead. The admission preface bypasses link shaping. Server acceptance counts successful local setup before watch authorization. Revocation has no guaranteed delivery time. The one-second drain for ending a session starts after enqueue. If the link fails, the reader relies on its lease.
