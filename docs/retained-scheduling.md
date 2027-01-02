# Reusing a delivery estimate across transfers

The native workspace requests `adaptive` as before. The [host](../crates/kui-cli/src/remote/document/host/origin.rs) can keep one short-lived hint on the physical guest connection. It uses no destination cache, extra network message or link profile. This is an estimate of useful bytes per credit, not a measurement of the network's raw bandwidth.

## Check the path before reusing a hint

- Track the last four individual block acknowledgements. If their IDs are consecutive and they arrive within 40 ms at both ends, record the smallest payload size in the group. The native receiver sets the optional boolean `Pipe.burst` on an asset acknowledgement when its four most recent deliveries span at most 40 ms. The server checks its own times independently. No timestamps or measured link settings cross the wire. Missing feedback disables reuse and the ordinary delay controller still works. A single cumulative reply cannot establish a burst. Keep the largest such observation for this transfer.
- On close, require a fully emitted asset, feedback through at least block 12 and a demonstrated size above 3 KiB. Keep that size and the last acknowledgement time. This proves neither receipt of the tail nor application success.
- The next accepted asset consumes the hint. A new connection starts empty. Sequence numbers, credits, queued data, delivery floor and foreground state start fresh for every stream. Expire the hint 15 seconds after its observation.
- Start with the usual four 3 KiB blocks. Four consecutive individual acknowledgements within 40 ms for blocks of at least 3 KiB allow the host to raise the size to the previous estimate. This can happen again during the short lifetime of the hint. After a rate cut, all four observations must come from blocks sent after the cut. Spaced feedback uses the ordinary [delay controller](adaptive-scheduling.md). The 16 KiB block and four-credit ceilings still apply. Network buffering can compress acknowledgements. This heuristic cannot guarantee available capacity or prevent the first edit from queueing.
- The host hands a ready data frame directly to an available writer if the control FIFO is empty. The local driver skips expired sleep deadlines and reserves room for small probe replies behind slow data without increasing its four-data-frame queue.

See the [separate connection trial](split-transfers.md) for a follow-up on abrupt slowdowns and the unshaped LAN regression.

## Compare

Use the [workspace setup](adaptive-scheduling.md#reproduce). **F6** starts the transfer. After completion press **F6** again. Use **F3** between or during downloads to change the link. **F4** cuts the connection and discards the estimate.

```sh
python3 -Bu experiments/watch-fleet/documents.py --shop --oidc --workspace --retained --samples 10
```

For the three-host version use the [public trial](public-documents.md#reproduce-the-two-client-test) with `--workspace --retained --samples 10`. Use matching probes and server. Each client opens two documents, finishes a 1 MiB adaptive primer without shaping, then downloads the same bytes again on that connection. PRIME reports primer microseconds and first measured block length. The second download uses one of the following strategies.

- **cold** discards the hint and uses the previous adaptive policy.
- **adaptive** checks and can use the hint.
- **scheduled** selects fixed 16 KiB blocks in the unshaped comparison.

Both clients run concurrently in opposite policy order. On unshaped links three rounds (fast1–fast3) rotate each policy through each position. Each pair uses a new connection. Profile 0 stays unshaped. Profile 2 changes to 256 kbit/s with 100 ± 35 ms each way immediately after the primer. Step changes at 128 KiB and restores the unshaped profile at 640 KiB of the second transfer. Two consecutive edits follow each of five milestones. The timer covers both panes' server replies, excluding painting and the wait for the milestone. Report only edits finishing during the download. For the step compare edits entirely in the slow portion separately from the full-file duration. Each slow or changing cell has two measured downloads and each fast cell has six. This simulator shapes application frames and has no packet loss model.

The harness withholds the initial document acknowledgements while the primer runs, and the previous pair while waiting for each milestone. A primer taking close to 30 seconds or a similarly long milestone gap can exceed the document credit deadline. Use this driver only when an unshaped primer comfortably fits. The interactive workspace acknowledges independently.

## Final release trial

An x86-64 Ubuntu server hosted the shop. Alice used macOS, Bob used arm64 Linux. They ran concurrently over direct LAN and through a temporary Cloudflare Tunnel to the same gateway with the [public trial's DNS override](public-documents.md#reproduce-the-two-client-test). The browser trial used disposable Keycloak accounts.

Times are in milliseconds for **both pane replies** and seconds for the whole second file. Transfer time is a mean, edit time a median. The maximum is the slowest included edit. The **step** rows count edits starting at or after 128 KiB and ending below 640 KiB. Other rows include every measured edit completed before the file ended. On the fast path, compare all three policies within the same route. The fixed policy knows the opening profile.

| Route | Link | Policy | Edits | Median ms | Max ms | File s | Jumps / files |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| WSS | fast | scheduled | 60 | 325 | 1108 | 5.40 | 0/6 |
| WSS | fast | cold | 60 | 298 | 899 | 7.05 | 0/6 |
| WSS | fast | adaptive | 60 | 278 | 908 | 5.64 | 6/6 |
| WSS | 2 | cold | 20 | 649 | 1722 | 42.75 | 0/2 |
| WSS | 2 | adaptive | 20 | 682 | 1945 | 42.38 | 0/2 |
| WSS | step | cold | 12 | 594 | 1918 | 25.58 | 0/2 |
| WSS | step | adaptive | 12 | 605 | 2325 | 25.26 | 2/2 |
| LAN | fast | scheduled | 60 | 132 | 666 | 1.98 | 0/6 |
| LAN | fast | cold | 60 | 224 | 727 | 3.32 | 0/6 |
| LAN | fast | adaptive | 60 | 203 | 727 | 3.81 | 4/6 |
| LAN | 2 | cold | 20 | 569 | 792 | 34.59 | 0/2 |
| LAN | 2 | adaptive | 20 | 519 | 689 | 37.18 | 0/2 |
| LAN | step | cold | 12 | 385 | 2055 | 20.01 | 0/2 |
| LAN | step | adaptive | 12 | 514 | 2189 | 20.43 | 2/2 |

A jump means at least one pair of adjacent blocks increased by more than 2×. The cold controller cannot do that. This gives a lower bound on transfers that reused the hint. Smaller increases can also be reuse. See the [per-transfer records](../experiments/watch-fleet/traces/retained-transfer.csv) for primer times, first eight block lengths and first such jump (one-based, zero if absent). The [edit records](../experiments/watch-fleet/traces/retained.csv) give timing and progress per action. In the traces, `adaptive` means retention enabled and `scheduled` is fixed.

On unshaped WSS, reuse cut mean download time by **20%** relative to starting cold. It recovered most of the gap to the fixed policy. One cold transfer took 13.79 s. The medians were 6.15 s cold, 4.68 s retained and 4.83 s fixed. The link was variable enough for the order to differ by statistic. This sample cannot establish that either fixed or retained is generally faster.

On unshaped LAN, reuse lost on mean transfer time to both alternatives. The retained runs ranged from 1.13 to 7.78 s. Two runs have no jump above 2×. On the LAN drop between files, mean transfer time also rose while median edit time fell. Short-term observations alone do not establish the cause. Keep fixed blocks as the reference for known, stable links.

On the public connection that slowed **between** files, the two-sided check avoided both large jumps seen with sender timing alone. The mean difference was under half a second and small compared with variation between runs. Treat this as recovery from the tuning regression.

When the public link slowed **during** the file, both retained transfers had already increased their sending rate. The first edits after the drop took 2,179 and 2,325 ms versus 630 and 1,918 ms cold. The next edits took 684 and 583 ms versus 705 and 756 ms cold. Draining the outstanding window remains a real cost. A stricter first-response objective would require a lower byte ceiling or a way to keep interactive traffic out of the queue.

All 520 edits finished during the measured transfers. Each of 52 connections (one primer and one measured asset apiece) completed both digest checks and the probes on both documents. The driver recorded 225 renewals.

This is a short trial on one network and one object size. It does not measure general Internet performance, fairness across users or a production service-level objective.

## Tuning failures

An earlier version immediately reused up to 8 KiB per block and the previous delay floor. On the public path with a slowdown between files, mean transfer time rose from 36.71 s cold to 48.46 s with immediate reuse. The first edit took 960 and 928 ms with that optimization. A fast path's old floor made routine delays on the new path look like congestion. The implementation now spends the opening flight checking the estimate and always learns a fresh floor.

A second design checked the new opening flight against the old minimum delay before reusing the previous final block size. On the unshaped public path it averaged 7.06 s versus 7.87 s cold and 5.34 s fixed. Some acknowledgements arrived close together after long waits. This motivated testing delivery spacing independently of total delay and repeating the fast-path comparison. Neither tuning trial is pooled with the final results.

In the third trial the sender alone checked delivery spacing. The tunnel grouped acknowledgements even though the receiver recorded the first four blocks at 458, 552, 636 and 741 ms. On Bob’s slow link this restored 16 KiB blocks and the second edit took 2.14 s. A review also showed that replies from an old flight could undo an emergency cut. The current policy requires receiver confirmation and fresh post-cut evidence. The optional bit is a performance hint, never authority or additional credit.
