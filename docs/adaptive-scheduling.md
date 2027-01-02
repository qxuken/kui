# Adaptive asset scheduling in the native workspace

A [two-pane workspace](document-workspace.md) can now change its download rate in the middle of a transfer. The host sees acknowledgements and document actions on that connection. It gets no simulator setting, link estimate, client clock or new timing message.

**Use the adaptive policy when the path is unknown or may change.** In these trials it shortened a steady slow public download by 18% at a cost of 13 ms in median edit time. After a sudden slowdown it cut the median edit from 1,804 to 591 ms during the slow interval. It also regressed on both unshaped paths. This is a prototype default. Repeat across independent routes and longer sessions before shipping.

These results describe the original cold-start controller. The
[follow-up](retained-scheduling.md) changes how consecutive downloads start.

## Try it

Follow the [workspace setup](document-workspace.md#run-the-demo). Start a transfer with **F6**, change quantities and press **F3** to change the link while the transfer runs. The demo starts on the slow profile. From there, press **F3** once for unshaped traffic, then twice quickly to return to the slow profile before the download finishes. **F6** also cancels. A cut with **F4** still requires a manual download restart. Use matching builds. A host without the new schedule can reject the asset stream. There is no automatic fallback to a larger window.

## What changes on the wire

The workspace opens the guest asset with `schedule: "adaptive"`. The host keeps the existing foreground priority and the four-block credit limit. Only the amount of data per credit changes. Each KAT1 frame carries its actual byte offset. `Applied` still counts blocks, including when one cumulative reply covers several. The native client acknowledges each nonfinal block. The receiver checks continuity, total length and SHA-256. No new grant, extra socket or persistent estimate is involved. The shop exports one public 1 MiB test object. The host allows one active asset per guest connection and at most 4 MiB per object.

The [controller](../crates/kui-cli/src/remote/document/host/origin/adaptive.rs) runs on the server per transfer.

1. Start at 3 KiB per block. Keep at most four outstanding sequence numbers and local send timestamps. Time includes the host queue, delivery, reader and reply. Use the newest covered block once per valid acknowledgement.
2. Track the lowest observed delay. Set a target above it by half that delay, clamped to 155–260 ms. A document invocation tightens the allowance to one third, clamped to 85–160 ms. Hold that budget through the first decision at least a second after the last action. The server cannot anticipate the first edit.
3. Normally wait for four newly sent blocks after a decision. Use the lower delay from the last two when available to reduce sensitivity to a late reply. More than 35 ms below target, double on short paths (under 160 ms) or grow by a third with a 512-byte minimum step. Above target by more than 35 ms, scale by target divided by observed delay. After four decisions inside the margin, probe with 512 extra bytes.
4. A sample above twice the target can cut immediately. Already queued blocks from before the cut cannot trigger another early cut. At the 1 KiB minimum, a full new flight still over budget can reset the delay floor. Cap at 16 KiB per block, hence 64 KiB of outstanding asset payload.

This controls how much work reaches the shared reliable stream. TCP retains responsibility for congestion control. Already queued bytes, a lost TCP segment, a stalled consumer and the upstream acknowledgement path can all delay an edit. A fast host with a slow reader and a congested network can look identical. The prototype makes no latency guarantee. It has no cross-connection fairness policy and does not prioritize data already in the socket.

## Reproduce

Use the release runner, fleet probe and [browser fixture](document-origin.md#try-it) from the workspace trial. To exercise the loopback driver, run

```sh
cargo build --release --locked --target-dir target -p kui-cli -p kui-watch-fleet --features document-sessions
python3 -Bu experiments/watch-fleet/documents.py --shop --oidc --workspace --adaptive --samples 10
```

For the three-host run, add `--workspace --adaptive --samples 10` to the [gateway trial](public-documents.md). Capture stdout. The driver accepts 5–20 samples with assertions enabled. It emits EDIT for each change, BLOCKS for cumulative bytes and microseconds since the download started, and DONE for verified bytes, elapsed microseconds and renewal count. Without `--adaptive` the original wide versus scheduled experiment remains available.

The server ran on x86-64 Ubuntu. Alice used macOS and Bob used arm64 Linux concurrently. Each had a separate connection. Both tried direct LAN and pinned guest TLS inside WSS through a temporary Cloudflare Tunnel to the Mac gateway. The clients used a public DNS answer supplied by the lab. Each route ran idle first on steady links. Alice ran fixed first and Bob adaptive first. The two clients progressed independently. The experiment uses release fleet clients with native decoding, outside the window system.

- **0** adds no shaping. **2** adds 100 ± 35 ms each way and 256 kbit/s per direction, shared by streams on each connection. These are application-frame delays. No packet loss was injected.
- **Step** starts on 0, switches to 2 on the first block reaching 128 KiB and back to 0 at 640 KiB. Already scheduled frames keep their deadlines. Only the driver changes the profile. The fixed comparison chooses 3 KiB on 2 and 16 KiB otherwise at open, including 16 KiB throughout the step. Both policies have four credits and identical priority.
- Two consecutive edits start at or after each of 0, 128, 320, 512 and 640 KiB. The first waits for data. Idle edits run back-to-back. The timer excludes that wait and includes acknowledging both previous documents, invoking a change and decoding both updated replies. Each result is checked against both pane contents. This measures server feedback, excluding local echo, admission and paint. A slow path taking 30 seconds to reach the next milestone can time out while withholding document credit.
- Download time includes opening, receiving and digest verification. Final liveness checks and waiting for at least two admission renewals fall outside that timer. These are small paired trials. Network jitter, buffering and client scheduling affect the results.

## Release measurements

Each duration is the arithmetic mean of two 1 MiB transfers, one per client. Edit times in milliseconds are medians and nearest-rank p95s for **both** replies. Counts are individual edits finishing before the download completed. For the step rows, only edits starting at or above 128 KiB and ending below 640 KiB count. The transfer time still covers the whole file. At fewer than 20 samples p95 is the maximum.

| Path | Profile | Fixed n | Fixed median | Fixed p95 | Fixed s | Adaptive n | Adaptive median | Adaptive p95 | Adaptive s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| WSS | 2 | 20 | 646 | 928 | 47.67 | 20 | 660 | 945 | 39.21 |
| WSS | 0 | 20 | 288 | 434 | 4.59 | 20 | 327 | 463 | 6.72 |
| WSS | step | 12 | 1,804 | 2,102 | 20.18 | 12 | 591 | 2,204 | 24.28 |
| LAN | 2 | 20 | 426 | 547 | 34.56 | 20 | 444 | 543 | 34.17 |
| LAN | 0 | 20 | 101 | 144 | 1.32 | 20 | 162 | 343 | 2.37 |
| LAN | step | 10 | 2,071 | 2,205 | 18.84 | 12 | 506 | 1,292 | 20.28 |

On steady public profile 2, adaptive scheduling cut mean download time **18%**, from 47.67 to 39.21 seconds. Alice went from 49.17 to 36.32 seconds, Bob from 46.18 to 42.11. That works out to 26.1 KiB/s versus 21.5 KiB/s using aggregate bytes over total time. The median edit cost an extra 13 ms, p95 an extra 17 ms. The idle median was 609 ms. The theoretical payload-only time at 256 kbit/s is 32.77 seconds.

The public step cost about 4.1 extra seconds per file. The first edit after the drop took **2,204 ms for Alice and 1,312 ms for Bob** with adaptation versus 2,102 ms each fixed. The very next edits took **508 and 491 ms** versus 2,066 and 2,061 ms. After the link recovered, the first adaptive edit took 450 and 377 ms versus approximately 1,536 ms each fixed. A single shared stream still exposes the first edit to bytes already queued.

On unshaped WSS the conservative start and later cuts cost time. Fixed won both download time and median edit latency. The difference between 4.59 and 6.72 seconds matters for a short file. Each new asset starts cold even when the connection is warm. The implementation has no way to tell a busy tunnel from a link with a persistent bottleneck.

Steady LAN profile 2 was close. In the LAN step, two fixed-policy edits crossed the recovery boundary and are excluded from the slow portion. Even including all ten edits per client across the whole step, median edit latency fell from 2,003 to 461 ms on LAN and 1,570 to 512 ms on WSS. All 240 loaded edits finished before their downloads ended. Across 32 trials we checked 320 edits, 24 downloads and 162 admission renewals.

The next comparison should test a short-lived estimate shared across consecutive assets on one connection. Clear it on reconnect and compare against cold starts, particularly when a formerly fast path slows down between files. The first edit after a slowdown and the slowest edits matter as much as average throughput.

## Evidence and review

- [Edits](../experiments/watch-fleet/traces/adaptive.csv) include the first pane, both panes and the cumulative bytes bracketing the update. [Transfer records](../experiments/watch-fleet/traces/adaptive-transfer.csv) include idle trials with zero bytes. [Block records](../experiments/watch-fleet/traces/adaptive-blocks.csv) retain the first block, every change in delivered size, milestone crossings and the last block. The short final block is the remainder of the file.
- **Network control reviewer.** Fixed slow reaction to a sudden queue, short-lived input hints and baseline drift. The deterministic credit, path change, jitter and FIFO tests passed. Re-review found no outstanding controller blocker.
- **Stream lifecycle reviewer.** Added partial-credit tests through the asset tail, rechecked completion before declaring a paced download stalled, and bounded the gap between samples. Re-review accepted the lab limits above.
- **Measurement reviewer.** Replaced sparse samples with bursts at the link changes, guarded against disabled assertions, and separated the slow portion from the rest of the step. The tuning pass is excluded from the release table. The reviewer independently reproduced the reported comparisons from the traces.
- In a separate macOS window smoke test a running transfer survived a profile change, a second download completed, and both documents reopened after a forced disconnect. The fleet timings do not measure frame delivery to the screen.

## What failed during tuning

The first local controller left 280 ms of idle slack. With edits spaced every tenth of the file, the first poor-link downloads both took about 34 seconds. The adaptive edits cost roughly 150 ms more. We reduced slack on short paths and used bursts in both subsequent trials to exercise the active budget.

The first tunnel trial with bursts took 47.11 s adaptive versus 45.92 s fixed on steady profile 2. Median edits took 566 and 584 ms respectively. A single late acknowledgement could shrink a block even when the previous one showed no backlog. We added the two-sample filter, proportional growth and bounded slack for longer paths. Those changes were tested together.

A deterministic 4 MiB FIFO test also exposed baseline drift. Raising the minimum delay on each steady decision turned a 296 ms first sample into an 824 ms estimate on a constant path. The regression now checks idle and continuous input at 32,000 bytes/s with 200 ms round-trip propagation. Capacity probes change block size while keeping the measured floor. Other tests cover cumulative credit, variable offsets, sudden slowdown, recovery and an isolated late reply.
