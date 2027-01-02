# A second connection for public assets

The [shared scheduler](retained-scheduling.md) sometimes left the first edit after a sudden bandwidth drop waiting over two seconds. A separate socket gives the viewer an independent path through the two TLS streams. **It still matters which bytes the bottleneck serves next.** With a FIFO queue the stall survived. Keep the single adaptive connection as the default.

## Try it

Use matching session-enabled builds. From the repository root, follow the [workspace prerequisites](document-workspace.md#run-the-demo), then run

```sh
KUI_SPLIT_BULK=1 python3 -B experiments/watch-fleet/documents.py --shop --viewer --workspace --demo-device
# Or connect to your running trusted shop
KUI_SPLIT_BULK=1 target/release/kui connect "$SHOP_LINK" --workspace basket --stats
```

Press **F6**, edit quantities, then press **F3** to change the link. Start another transfer shortly after the first finishes. The stats line counts successful bulk connections on the current primary. Both files should use one if the bulk socket stays live. The counter alone cannot distinguish reuse from a fallback after idle expiry. Use the strict fleet comparison below to require a second socket. **F6** during a download cancels it. **F4** drops both transports. The views reopen with their own cursors. Restart the file yourself. The demo checks the digest and discards the bytes.

## What changed

- The [client](../crates/kui-cli/src/session/origin.rs) dials lazily from the transfer thread. On direct TLS it opens a new TCP connection. On the public path it requests a second WebSocket through the same gateway. The inner TLS handshake uses the same site pin, a distinct `kui-bulk/1` ALPN, and the same guest credential and actor check. No new app identity or browser approval is needed. The tunnel can still share an upstream connection.
- The [host](../crates/kui-cli/src/remote/document/host.rs) checks for a live visitor origin with that actor. It admits at most one bulk socket per such actor, two across the host, in addition to eight primary peers. The gateway still allows twelve upgraded sockets. Every extra socket has its own TLS state, queues, heartbeat and lease. There is also a client driver thread. The primary still supports its existing asset stream. Budget for one export per peer.
- The new role allows origin framing, probes, renewals and [asset streams](../crates/kui-cli/src/remote/document/host/origin.rs). It cannot open a document, subscription or browser flow. The client requests fixed 16 KiB blocks with four credits. The host still accepts the existing asset schedules. The only readable content is an explicit named `session_assets` export of up to 4 MiB, **public to all visitors**. Admission matches the live actor, without proof of a particular primary generation. A late dial can meet a newer primary for that actor. Keep private resources outside this design.
- Closing the primary retires its admitted child before the host admits another peer. Renewal cannot keep an empty bulk connection alive indefinitely. An idle client releases it after about 15 seconds, and the host allows 30 seconds without streams. An active stalled asset has a separate 30-second limit.
- Viewer setup failure falls back to the adaptive path on the existing primary. Cancellation and primary loss stop the attempt. A failed transfer after successful setup needs an explicit retry. The benchmark uses strict modes and checks the successful dial count, so an unavailable bulk path fails the trial.

## Measure it

Follow the [fleet and browser setup](document-origin.md#try-it). For a local check use

```sh
cargo build --locked --target-dir target --release -p kui-cli -p kui-watch-fleet --features document-sessions
python3 -Bu experiments/watch-fleet/documents.py --shop --oidc --workspace --split --samples 10 > /tmp/kui-split.log
python3 -B experiments/watch-fleet/split_report.py /tmp/kui-split.log
```

The report accepts a complete log. Use `--out EXISTING_DIRECTORY` to write numeric traces. Avoid publishing raw lab logs. See [the public recipe](public-documents.md#reproduce-the-two-client-test) for the host, tunnel, DNS and disposable provider options. Append `--workspace --split --samples 10` to its `documents.py` invocation, include the fleet options for remote nodes, and redirect stdout to the log before cleanup. The hosted experiment used the Ubuntu x86-64 server with Alice on macOS and Bob on arm64 Linux. Both clients ran concurrently and reversed policy order. These measurements exercise guest transfers and document responses. Browser sign-in has its own tests.

Each fresh primary opens the shop and basket, downloads a 1 MiB primer and downloads the same object again. A new quantity edit waits for both pane responses before the next edit. Timing starts at the native probe and excludes painting. Ten edits are attempted in pairs at 0, 128, 320, 512 and 640 KiB, starting after the first block. These are short closed-loop samples. The two clients can reach different phases at different times.

| Mode | Connection and delivery |
| --- | --- |
| adaptive | One socket with the existing retained estimator. |
| scheduled | One socket, fixed 16 KiB measured blocks. Like adaptive it uses an adaptive primer. |
| fifo | Two sockets and fixed 16 KiB blocks. All already read frames reserve their full place on a common byte clock. |
| split | Two sockets and fixed 16 KiB blocks. During shaping the bulk reader yields between quanta so foreground frames can pass. |

Both two-socket modes include the extra dial in the primer and reuse it in the measured transfer. The single-socket fixed control separates block choice from connection choice. Comparing fifo to split isolates the simulated queue policy. There is no second bandwidth allowance.

Each client has one serialization clock per direction. Jitter and ordered propagation are per socket. At 256 kbit/s the split bulk reader reserves 1,200 bytes at a time, about 37.5 ms, and yields before reserving more. At higher rates it batches to limit timer overhead. Interactive frames reserve their whole size. This models a bottleneck favoring interactive traffic. It does not implement fair queueing, TCP packet loss or a priority guarantee on the Internet. The simulator shapes application frames after reading them from real connections. The two streams can still contend in the kernel, Wi-Fi, gateway or tunnel.

## Release results

Fast runs were unshaped, with three rotations per client. Profile 2 introduced 256 kbit/s with 100 ± 35 ms one-way delay between files. Step applied the same limit after delivery crossed 128 KiB of the second file, returning to unshaped at 640 KiB. Data already in flight can move the first edit past the threshold. The slow rows have two files each, fast rows six.

Edit times are milliseconds to both panes. Step counts only edits starting at or above 128 KiB and ending below 640 KiB. The last column reports the first edit starting at or above 128 KiB for Alice and Bob individually. File times in seconds include the entire second file. Pair time sums primer and file, excluding primary setup and the gap between them.

| Route | Profile | Mode | Edits | Median ms | Max ms | Mean file s | Median file s | Mean pair s | First after drop ms |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| LAN | fast | adaptive | 60 | 130 | 487 | 1.76 | 1.40 | 2.45 | – |
| LAN | fast | scheduled | 60 | 115 | 508 | 1.71 | 1.36 | 2.17 | – |
| LAN | fast | split | 60 | 116 | 479 | 1.72 | 1.31 | 2.05 | – |
| LAN | 2 | adaptive | 20 | 452 | 544 | 34.11 | 34.11 | 34.43 | – |
| LAN | 2 | split | 20 | 397 | 876 | 33.42 | 33.42 | 33.81 | – |
| LAN | step | adaptive | 12 | 431 | 2193 | 19.82 | 19.82 | 20.13 | 2188/2193 |
| LAN | step | scheduled | 10 | 2089 | 2203 | 18.56 | 18.56 | 18.87 | 2199/2203 |
| LAN | step | fifo | 10 | 2075 | 2103 | 18.75 | 18.75 | 19.03 | 2035/2029 |
| LAN | step | split | 12 | 372 | 479 | 17.11 | 17.11 | 17.40 | 373/354 |
| WSS | fast | adaptive | 60 | 314 | 908 | 6.67 | 5.79 | 9.42 | – |
| WSS | fast | scheduled | 60 | 292 | 912 | 4.24 | 4.29 | 7.39 | – |
| WSS | fast | split | 60 | 299 | 913 | 4.53 | 4.23 | 7.36 | – |
| WSS | 2 | adaptive | 20 | 583 | 2433 | 40.10 | 40.10 | 42.64 | – |
| WSS | 2 | split | 20 | 561 | 1824 | 33.77 | 33.77 | 36.46 | – |
| WSS | step | adaptive | 12 | 604 | 2292 | 21.98 | 21.98 | 24.63 | 2292/2264 |
| WSS | step | scheduled | 12 | 2062 | 2131 | 19.79 | 19.79 | 22.52 | 2131/2108 |
| WSS | step | fifo | 12 | 2047 | 2126 | 19.54 | 19.54 | 22.55 | 2100/1789 |
| WSS | step | split | 12 | 728 | 1173 | 18.40 | 18.40 | 21.05 | 805/704 |

The [edit records](../experiments/watch-fleet/traces/split.csv) cover 600 edits. Every edit finished before the transfer ended. Four LAN edits in the two fixed FIFO cases crossed the end of the slow window, explaining the smaller step counts. The [transfer records](../experiments/watch-fleet/traces/split-transfer.csv) cover 60 measured downloads and 60 primers. All files passed digest verification. Each primary renewed at least twice and both panes answered the final probes. Both split modes opened exactly one additional connection per pair.

### Decision

Keep the experiment opt-in.

- **The first edit improved under interleaving.** On the public route it fell from 2.29 and 2.26 s to 805 and 704 ms. The slow-window maximum fell from 2.29 to 1.17 s, while the median rose from 604 to 728 ms. Two sockets behind the simulated FIFO still took up to 2.13 s. A second TLS connection alone cannot guarantee low latency.
- **The fast LAN gap was negligible in this run.** Split averaged 1.72 s against 1.71 s fixed and 1.76 s adaptive. The earlier 3.81 s adaptive regression did not recur at the same magnitude. Bob's last split and fixed files took 3.84 and 3.63 s. Six files per mode are too few to establish a lasting speed advantage.
- **Fixed blocks account for much of the fast-path throughput.** The public split mean was 32% below adaptive, yet 7% above fixed. Including the primer, split and fixed were within 0.04 s of each other on average. Primer policies differ, so these figures cannot isolate handshake cost.
- **Look for real bottleneck behavior before changing defaults.** Repeat with a router shaping actual packets, with competing users, larger files and more paths. Measure the extra connections' memory and CPU. If a FIFO dominates, limit bulk bytes outstanding on the second socket too. That trades throughput for a lower queue bound.

### Review and verification

The performance review added the fixed shared control on the changing link, the two-socket FIFO control, absolute timing inside bulk frames and paired transfer totals. Lifecycle review led to cancellable setup, idle release on both ends, bounded bulk frame reads and explicit handling of measurement-mode changes. Operator review added log checks and clarified fallback. The report rejects incomplete runs and uses ten samples by default. Pass the same `--samples` value as the driver if changing it.

The release viewer completed two downloads with one bulk dial. In a separate run two cancellations separated by 18 seconds showed the dial count advance from one to two. Cutting the primary while downloading reopened both views. The [site test](../experiments/watch-fleet/site_test.py) checks the negotiated roles using a disposable loopback guest, including a missing parent and duplicate child, unavailable documents and watches, export access and child closure. It also runs both repeat-download modes through the native probe. The three-host measurements preceded a diagnostic counter in the viewer, a redundant small-frame loop guard and test-only changes. The unshaped and 256 kbit/s scheduling choices are unchanged.
