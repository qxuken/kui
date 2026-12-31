# Shared native wakeups for GUI pipes

**Use native delivery for this macOS prototype.** It removes a Python process per live reader or relay. The main benefits are memory and simpler supervision. The additional cost of each selection stage remains visible. A user dragging a selection through a long chain still waits for each process to decode, validate, compute and publish.

## Try it

From the repository root on macOS, build the release runner for `prototype/native-pipes` and launch the grouped capture demo.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release -p kui-cli
python3 -B experiments/gui-pipes/run.py \
  --producer experiments/gui-pipes/new-source/source.lua \
  --transform experiments/gui-pipes/by_specimen.lua \
  --via experiments/gui-pipes/holdout/panel.lua \
  --also experiments/gui-pipes/new-sink/panel.lua \
  --workspace target/native-pipes-demo
```

Pin, save, stop and recall in Activity. Check both readers. Follow 8 reconnects to live input. Remove the producer and transform arguments to use Harbor. The Python launcher stages the trusted modules, owns the workspace lock and cleans up. In native mode, all publications, wakeups and UI updates run inside Kui and the OS. The watcher script is absent from native staging. Use `--delivery events` to reproduce the kqueue helper control. Use `--delivery poll` for older release runners or the 25 ms portable comparison. Only macOS was measured. A failed native registration surfaces an error. There is no silent fallback during a run.

## What is shared

The OS distributes one content-free wakeup to subscribers of the same name. One writer owns one spool file. The [bridge](bridge.lua) atomically replaces it **before** posting. [Rust](../../crates/kui-cli/src/modules/pipe_events.rs) registers a block on the global dispatch queue and delivers a tagged wake through each runner's existing inbox. Only the Lua thread reads the file. One pending wake per registration covers a burst. The owning host rearms immediately before the read, so a write during that read can schedule another. Clicks and timers leave the gate alone. Old registration IDs cannot rearm a replacement. Dropping the userdata cancels registration.

There is no shared Lua heap, shared decoded object or per-reader worker thread for delivery. OS queue scheduling, one Kui process per participant, individual file reads and JSON decoding remain. This is local fan-out for replaceable snapshots. Selections, corrections, withdrawals, membership and ordering still use the frozen Lua contracts. The chart, transform and panel **hosts** now call `B.is_poll` to consume tagged notifications. Upgrade the staged hosts and bridge together. Producer, mapper, selector and consumer modules have no transport dependency. The spool can carry an optional saved or pinned origin outside the cut for panel captions. Missing origin carries no assurance of freshness.

- Register before the initial read. Producers must post on every live replacement including renewals. A raw rename from an external process can be invisible until another wake or lease check. Use the helper control for an unmodified filesystem writer.
- A missed post can delay the first value or a stop. Healthy sources republish roughly once a second. A live relay only forwards an advancing source lease. A stopped output or detached pin renews independently. A failure after rename leaves the new heartbeat installed. Deadline checks run about once a second against whole-second timestamps. The original stamp plus four seconds is the expiry threshold. Clock steps, OS scheduling and suspended processes affect detection.
- A new subscription with no readable value depends on the next successful post. Multiple lost posts can leave it waiting. A crashed source may publish no successor. A suspended subscriber can skip an entire pause. A snapshot is unsuitable for orders, receipts or audit history.
- This is a trusted, same-machine experiment. The macOS main app must opt in with a staged `.kui-native-pipes` marker. That marker and the digest of the exact absolute path are routing conventions. Neither grants isolation. All participants must agree on path spelling. Other local processes could observe timing or request redundant refreshes. File permissions and trust still matter. There is one live input per process, up to sixteen selection stages and four transforms, 32 rows, 128 KiB envelopes and 384 bytes of ancestry. Long names and revisions can exhaust ancestry first.

## Measurements

For eight stages feeding eight readers, **native kept the event latency advantage**. The repeat measured 23.26 ms p95 versus 22.69 ms with helpers and 207.70 ms with polling. A 0.57 ms difference from the helper baseline bought 16 fewer processes, 44% lower summed physical footprint and 15% less process CPU per source update. All three delivered all 512 terminal observations. On a 60 Hz display, 23 ms already exceeds one frame interval before drawing.

Each row below uses the reverse-order repeat, with first-pass p95 alongside for comparison. Stages exclude the publisher and terminal readers. Memory is summed MiB after activity. CPU/update is milliseconds across the graph. Latencies are milliseconds from source model publication to terminal model receipt. The regular runs used 64 publications at a requested 100 ms interval, about 9.4 Hz. All readers saw all 64 in every regular graph on both sweeps.

| Stages | Readers | Mode | Procs | Footprint | RSS | Idle CPU % | CPU/update | p50 | p95 | First p95 |
|---:|---:|:---|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 1 | events | 3 | 21.7 | 54.0 | 0.56 | 4.37 | 3.0 | 3.62 | 3.69 |
| 0 | 1 | native | 2 | 13.8 | 38.6 | 0.36 | 3.21 | 2.39 | 3.69 | 4.12 |
| 0 | 8 | events | 17 | 125.4 | 305.5 | 1.83 | 11.9 | 2.84 | 4.84 | 4.74 |
| 0 | 8 | native | 9 | 62.8 | 181.3 | 1.48 | 10.1 | 3.07 | 4.46 | 4.48 |
| 0 | 16 | events | 33 | 244.3 | 593.1 | 3.51 | 25.77 | 4.57 | 6.44 | 6.76 |
| 0 | 16 | native | 17 | 118.5 | 344.3 | 2.04 | 21.28 | 4.38 | 6.42 | 6.42 |
| 8 | 1 | events | 19 | 154.6 | 357.3 | 2.42 | 22.54 | 18.93 | 21.76 | 21.69 |
| 8 | 1 | native | 10 | 84.7 | 217.9 | 1.37 | 21.66 | 20.11 | 22.93 | 23.12 |
| 8 | 8 | events | 33 | 279.7 | 629.5 | 3.29 | 30.51 | 19.64 | 22.69 | 22.35 |
| 8 | 8 | native | 17 | 156.8 | 383.2 | 2.6 | 25.84 | 18.16 | 23.26 | 22.98 |
| 8 | 8 | poll | 17 | 151.2 | 379.1 | 27.16 | 49.93 | 154.22 | 207.7 | — |
| 16 | 1 | events | 35 | 306.1 | 679.0 | 3.7 | 31.13 | 24.08 | 28.07 | 26.40 |
| 16 | 1 | native | 18 | 176.0 | 418.3 | 2.88 | 26.06 | 22.52 | 28.79 | 27.39 |

- **Fan-out** · Sixteen direct readers used 118.5 MiB versus 244.3 MiB with helpers. Per-reader p95 was 6.42 versus 6.44 ms. Taking the last reader of each publication instead gave 6.87 versus 7.78 ms. Adding readers still multiplies decode work.
- **Depth** · With sixteen selection relays both event implementations took about 26–29 ms p95. In both sweeps native was slightly slower on deep chains. The eight-stage, eight-reader comparison against polling was about 9× faster. This is evidence for sharing wakeups. A useful next test would keep the independent panel API but fuse trusted pure projections into one process to isolate the cost of serial file and JSON boundaries.
- **Burst** · With eight stages and eight readers, 160 publications at a requested 10 ms interval produced 1,280/1,280 observations in each event mode. Actual rates were 80.3 Hz native and 79.7 Hz with helpers. Native p95 was 8.34 ms versus 9.03 ms, CPU/update 10.51 versus 12.83 ms. Both were faster at this cadence than at 9.4 Hz. Scheduling and warm-state effects are plausible explanations. We did not isolate the reason.
- **Stall** · In a separate suspension probe, fifteen readers received 1,500/1,500 while the sixteenth was stopped. The paused one received just the last of 100 after resume. One run measured 0.44 ms from SIGCONT to that callback and 6.88 MiB physical footprint for the stopped reader both before and after the burst. A repeat delivered 1,491/1,500 to the active peers (minimum 99/100 each), and the suspended reader caught up in 1.02 ms. Its footprint was 6.75 MiB at both samples. All peers converged in both trials. This illustrates latest-value semantics. It gives no worst-case guarantee.

## Method and limits

Apple M3 Pro, 36 GiB, macOS 27.3.1, Python 3.14.8. Keep Python assertions enabled. Local release binary built with `cargo build --offline --release -p kui-cli`. Run from this directory. The historical [poll benchmark](poll_cost.py) uses different endpoints and excludes its external writer.

```sh
python3 -B native_cost.py --idle 6 --count 64 > native-results.jsonl
python3 -B native_cost.py --case 8 8 --idle 2 --count 160 --interval 10 >> native-results.jsonl
python3 -B native_cost.py --delivery native events > native-repeat.jsonl
python3 -B native_cost.py --case 8 8 --delivery poll >> native-repeat.jsonl
python3 -B native_test.py
python3 -B launch_test.py
```

[First pass](native-results.jsonl) and [reverse order](native-repeat.jsonl) run one graph at a time, alternating mode order by case. The first regular sweep preceded the addition of footprint counters and some review fixes including the optional copy label. The second sweep includes those counters. Source publications in this probe never carry a copy label. Both use the same native wake implementation. These are short desktop runs with other activity. Small differences may be scheduling noise.

[Probe](native_cost.py) starts a native Lua publisher, zero to sixteen all-pass subset hosts and one or more terminal hosts. Every update replaces 32 rows. Headless latency starts immediately before validation, encoding, rename and notification. It ends on entry to the terminal consumer's receive callback, before writing its timing record. This omits display, frame pacing and pointer input. Source and terminal use the same system clock. A separate monotonic comparison rejects sampled clock-offset variation of 0.5 ms or more. Brief changes between samples remain possible. Percentiles use nearest ranks over delivered samples. The slowest-reader statistic covers revisions observed by all readers. Counts and final convergence are checked separately.

The process set includes the publisher, every relay, every terminal and their helper children. It excludes the Python measurement driver, launcher and system services such as notifyd. Stable PIDs and expected counts are checked at three snapshots. The benchmark uses Darwin process resource counters converted from Mach ticks. Idle CPU is a percentage of one core over six seconds with heartbeats. Active CPU is aggregate user plus system milliseconds per source publication, including measurement writes, the wait for the publisher's next timer tick and final observation. Summed RSS double-counts shared pages. Summed physical footprint is a separate OS accounting estimate. Both are snapshots. Neither is peak memory or a measurement of total machine savings. The occasional package-idle wake counter is insufficient to infer battery life.

See the [review and fault ledger](NATIVE-REVIEW.md) for evidence, scope and remaining risks.
