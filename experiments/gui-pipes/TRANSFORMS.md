# New data through existing Kui panels

This records the earlier trial at `4ce42c52`. See [native notification results](NATIVE.md) for the current default and host migration.

**The experiment worked.** One independent, trusted Lua process creates specimen rows. The existing chart, planner, moment scrubber and inspector consume them. Their source files, the original herbarium provider, the occurrence validator, panel host, Kit and the Kui viewer are unchanged relative to `a1a21eb7`. The runner stages a revised transport bridge alongside those modules.

## Try it

From this directory with a release runner at `../../target/release/kui` on macOS, run

```sh
python3 -B run.py --producer new-source/source.lua --transform by_specimen.lua \
  --via holdout/panel.lua --workspace ../../target/specimen-pipes-demo
```

Activity now selects **specimens**. Pin the current view. Switch the planner from 50% to 100% and check the IDs and totals in the inspector. The lower bounds on partial groups never enter its budget. Toggle a measured group in Activity to replan. Save copy stores the selected derived rows. Run `python3 -B run.py --input saved --workspace ../../target/specimen-pipes-demo` to reopen them without the original provider or mapper.

Move the grouping after an interactive panel to ask a different question.

```sh
python3 -B run.py --producer new-source/source.lua --input source \
  --via new-sink/panel.lua --transform by_specimen.lua --consumer holdout/panel.lua
```

Here the scrubber chooses individual moments before grouping. On the first sample, the latest moment has three A006 attempts, only one sized, giving a lower bound of 24,854,556 B. Earlier A006 captures do not enter the aggregate. With no `--via` before a transform, it receives the full source before the chart. Stop selection leaves that upstream computation running. The launcher prints the recipient chain. Only use modules you trust with local account access. Saved inputs can be consumed and selected, and the launcher currently only transforms live routes.

## Minimal contract

A subset panel still returns only keys. A [transform](transform.lua) is a producer with one input. Supply a module returning `{dataset="specimens", transform=function(cut) ... return rows end}`. Use ordinary Lua. Return up to 32 plain rows in ascending timestamp and bytewise ID order. The adapter validates the same [occurrence contract](CONTRACT.md), creates a fresh namespace and revision, records the input breadcrumb and preserves partial coverage. Invalid or incompatible output withdraws the previous result. The host assigns a new epoch on source identity change. A temporary outage keeps row identity within the run but starts a new delivery session. Relaunching creates a new namespace. No protected provenance or cross-run references are implied.

This is a summary of the **visible tail**. It cannot determine the newest 32 specimens across all time or establish archival completeness. Output ancestry is a bounded display path. A path beyond 384 bytes fails explicitly. Private code still has access to its input, so the adapter is no privacy sandbox.

### What counts as one specimen?

The source has capture IDs and labels. It has no authoritative specimen relation. For this synthetic trial [the mapper](by_specimen.lua) supplies a repeating twelve-batch accession register. Two maples with the exact same label belong to A001 and A007. Other batches revisit a specimen. Real use needs the collection's accession relation. Grouping by title would silently combine the maples.

Each derived row represents the current visible state of an accession. Its time and name come from its most recent visible attempt. Hold follows the accession as its latest time changes. Pin a snapshot for a fixed moment. Counts include attempts in view. A measured zero is known. If a size is missing, the caption shows a lower bound when possible and the numeric total is absent. An out-of-range total is explicitly marked overflow. Captions truncate at UTF-8 boundaries.

On the first cut 32 attempts produced seven specimens. Five had incomplete measurements. The two complete groups totaled **99,079,210 B**. At 50% the unchanged planner selected A004 at 49,447,010 B. At 100% it also selected A002 at 49,632,200 B. This is a smaller denominator than all known capture sizes. All eligible specimens share the measured category, so diversity optimization becomes trivial. This is an example of structural compatibility with a change in meaning.

## Delivery measurements

The two modes share atomic latest-value files. The former macOS default (`--delivery events`) uses [kqueue](watch_file.py) to notify the reader through an asynchronous Kui subprocess. The helper registers the directory before reading the current file identity, handles atomic renames, and waits for acknowledgement. Separate directories isolate stages. The [bridge](bridge.lua) coalesces requests until the input is read. Incidental reads may allow redundant wakes. There is no promise to deliver every intermediate revision. Writers still heartbeat, lease expiry still matters and a watchdog restarts a stalled helper. Other systems default to the 25 ms polling comparison path. This is a macOS prototype. Windows support was not tested.

[Raw measurements](delivery-results.jsonl) use the same release executable, 32 rows and 100 replacements per condition. The 0, 1 and 4 pass-through depths run concurrently within each mode. The clock starts just before replacing the file and stops at the terminal model observation tap sampled about every millisecond. These are neither screen latency nor network RTT. They include tap overhead. Percentiles cover observed replacements only.

| Intermediate panels | Poll p50 / p95 ms | Event p50 / p95 ms | Poll → event idle CPU | Poll → event summed RSS MiB |
|---:|---:|---:|---:|---:|
| 0 | 16.44 / 29.02 | 1.91 / 3.89 | 4.94% → 0.40% | 21.09 → 36.95 |
| 1 | 33.29 / 54.33 | 3.55 / 6.88 | 6.65% → 0.60% | 41.44 → 73.25 |
| 4 | 84.94 / 112.07 | 6.21 / 13.63 | 11.58% → 1.19% | 103.84 → 181.56 |

The main run used 211 ms spacing and delivered all 100 values in both modes. CPU is percent of one core over 60 idle seconds, including heartbeats and watcher children. Four-hop CPU quantization is roughly ±0.17 points for notifications and ±0.08 for polling. Summing RSS counts shared pages more than once. Four-hop active CPU went from 12.78% to 4.08% including the final drain.

At 10 ms spacing through four panels, notifications delivered 100/100 and polling observed 37/100. Event active CPU rose to 26.32% versus 17.40% for polling while processing more replacements. This single burst does not guarantee delivery. Event watchers still consume a process per reader. The next engineering step was a shared native notification backend to reduce memory and supervision costs.

### Specimen grouping itself

Three more runs per mode used 32 synthetic master scans across seven accessions, all assigned one probe timestamp per publication. This runs the real mapper and terminal host, with a simpler input distribution than the live mixed scanner. All six runs delivered 100/100 revisions at 80 ms spacing. Median per-run p95 went from **52.18 ms to 3.58 ms**. The event runs varied substantially, so retain the range. CPU sampling here was only five seconds. Use the 60-second comparison above for idle CPU.

| Mode | Per-run p50 ms | Per-run p95 ms | Median summed RSS |
|---|---|---|---:|
| Polling | 35.59, 30.15, 31.23 | 60.68, 51.67, 52.18 | 39.55 MiB |
| Notifications | 3.59, 1.58, 1.56 | 38.53, 3.52, 3.58 | 70.44 MiB |

These are local exploratory samples, with other desktop activity. Median-of-runs is not a pooled percentile. The polling comparison was run before a follow-up lease fix for inactive inputs. The probe supplied a live input throughout. The final caption wording was shortened after timing.

## Verification

The [review ledger](TRANSFORM-REVIEW.md) records 20 reviewers and return passes. Checks include 81 native cases across four suites, the original collection checks, 300 grouping replacements, both transport modes, live suspension and recovery, first publication failures and the reversed scrubber → mapper → planner route. The model tap in the [event test](event_test.py) observes actual raw rescan, eviction and return with the two maples. It does not measure final pixels.

Run from this directory with the same macOS release build, Python 3 and Lua 5.4 or newer. The process fault tests only signal their own children.

```sh
for f in test.lua subset_test.lua group_test.lua holdout/test.lua new-source/test.lua new-sink/test.lua; do lua "$f" || exit 1; done
for f in check.py trial.py faults.py transform_test.py concurrent.py flow_test.py event_test.py launch_test.py; do python3 -B "$f" || exit 1; done
python3 -B flow_test.py poll
for mode in poll events; do
  python3 -B poll_cost.py --delivery "$mode"
  python3 -B poll_cost.py --delivery "$mode" --interval 10 --idle 5
  python3 -B poll_cost.py --delivery "$mode" --group --interval 80 --idle 5
done
```

The release executable used for this trial had SHA-256 `cc2da62df5744b1c2cf78715033070a41ddaae5e55a3840d9514d04a7f5126b7`. The JSONL contains the main and burst runs followed by three grouping runs per mode. The first twelve rows are pass-through runs and omit the later group flag.
