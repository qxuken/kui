# Trusted transformations in one Kui runtime

**Keep sharing opt-in.** Eight small transforms plus a source and a reader took 25–26 MiB in shared mode versus 73 MiB across separate processes. Both release sweeps also showed lower CPU and p95 at that depth. In the two-transform specimen app the memory saving was about 7 MiB. Its p95 moved in opposite directions across the two sweeps.

The useful separation is between a **logical transformation** and a **process boundary**. The same module and occurrence value work in either placement. Choose separate processes for independently supervised or potentially blocking stages. A pipeline of trusted, bounded, synchronous transformations can share a Lua state. The viewer has no new protocol, schema or expression language.

## Try the release demo

From the repository root on macOS, build the release binary and run

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release -p kui-cli
python3 -B experiments/gui-pipes/run.py --runtime shared \
  --producer experiments/gui-pipes/new-source/source.lua \
  --transform experiments/gui-pipes/by_specimen.lua \
  --transform experiments/gui-pipes/allocation.lua \
  --via experiments/gui-pipes/holdout/panel.lua \
  --also experiments/gui-pipes/new-sink/panel.lua \
  --workspace target/shared-pipes-demo
```

Close the windows before reusing the workspace. Swap `shared` for `process` to compare. Python stages and supervises the app. The live data path uses the [native notifications](NATIVE.md) from the previous experiment.

The unchanged herbarium source feeds the unchanged specimen grouper. The [allocation mapper](allocation.lua) estimates storage for one hypothetical archive per visible specimen using 4 KiB blocks, excluding compression, metadata and storage overhead beyond rounding. Missing inputs stay unknown. The first cut has seven specimens and two known estimates, A002 at 49,635,328 B and A004 at 49,451,008 B. Toggle a bar, save and recall, or set the planner to 100%. The chart total now says how many rows have sizes. Row labels identify estimates. This exercise also shows the limits of structural compatibility. A generic consumer may silently interpret an estimate as a measurement.

## What changed

- [The launcher](run.py) puts each consecutive run of `--transform` modules into a single headless Kui host when explicitly requested. A chart or interactive `--via` panel splits the run. Readers, producers and panels retain their own processes and lifetime. The default remains one process per transform. A shared host death is reported with its affected map numbers and the remaining windows stay open.
- [The host](transform.lua) runs the same state transition in both modes. It assigns each stage its own namespace, epoch, revision, session and ancestry. A mapper still returns `{dataset=..., transform=function(cut) ... return rows end}`. The [public cut](CONTRACT.md), [selector](PORTS.md), validator, original producer and existing consumer modules are unchanged. There are no changes to Rust or the viewer in this step.
- A segment reads once, validates every new intermediate cut and publishes once at its boundary. Internally it copies scalar row fields into fresh Lua tables. This prevents a mapper's reusable buffer from changing a previous publication. It normalizes whole-valued floats and empty arrays, retaining only metadata between stages and the final value for renewal. The implementation avoids internal serialization but still allocates and validates each hop. Outer JSON files, notifications, and independent terminal decodes remain.
- Invalid results and exceptions withdraw output. A duplicate revision skips work. Returning after an interruption rotates the session, while a changed source identity also changes the epoch. Active relays cannot extend the source lease. Full UUIDs now use a URL-safe 22-byte spelling so four ordinary maps fit more often. Ancestry still fails at byte 385. The launcher accepts at most four transforms. The eight-stage harness uses deliberately short synthetic identifiers.
- Sharing changes the scheduling model. Each observed input runs through a segment synchronously. A process chain may skip additional intermediate replacements, so identical per-stage revision numbers are expected only for the same observed history. Side effects, mutable globals, independent retries and per-event processing are outside the equivalence claim. All modules have local account access. Process mode provides fault separation and no permission sandbox. A hung shared mapper blocks every stage in its segment. There is no automatic restart.

## Evidence for removing internal serialization

[The parity test](shared_test.py) counts calls during the first nonempty publication in the actual Lua hosts. Counts cover the four transform stages only.

| Four stages | Hosts | File reads | JSON decodes | JSON encodes | File writes | Renames |
|---|---:|---:|---:|---:|---:|---:|
| Process | 4 | 4 | 4 | 8 | 4 | 4 |
| Shared | 1 | 1 | 1 | 2 | 1 | 1 |

The bridge re-encodes the incoming envelope to check canonical bytes before it encodes the outgoing publication. The two remaining encodes belong to these boundaries. The test also compares complete live envelopes, including identities, ancestry and timestamps. Withdrawal heartbeats have independent local timestamps.

## Release results

Each cell shows **process → shared**. Memory is the sum of physical footprint snapshots in MiB after delivery. CPU is aggregate user plus system milliseconds per source publication. Latency is p95 in milliseconds, from before source validation to the terminal native Lua receive callback. The graph includes the publisher, all transform hosts and all readers. The two sweeps reversed mode order. No samples were discarded. All fourteen primary pairs had complete delivery.

| Workload | Stages | Readers | MiB 1 | MiB 2 | CPU 1 | CPU 2 | p95 1 | p95 2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Increment | 1 | 1 | 20.8 → 21.0 | 21.0 → 20.8 | 3.55 → 3.51 | 2.69 → 4.66 | 5.79 → 10.76 | 3.58 → 9.62 |
| Increment | 2 | 1 | 29.2 → 22.6 | 29.3 → 22.1 | 4.96 → 5.84 | 2.59 → 1.85 | 18.66 → 15.28 | 9.3 → 1.73 |
| Increment | 4 | 1 | 43.3 → 23.3 | 43.9 → 23.0 | 7.72 → 4.07 | 6.24 → 7.81 | 22.24 → 15.13 | 12.08 → 8.01 |
| Increment | 8 | 1 | 72.5 → 26.2 | 73.3 → 25.3 | 17.79 → 5.99 | 11.99 → 7.3 | 48.57 → 16.68 | 19.37 → 9.01 |
| Increment | 4 | 8 | 112.3 → 91.6 | 112.3 → 92.7 | 14.03 → 9.71 | 22.74 → 15.03 | 26.89 → 12.81 | 16.0 → 8.32 |
| Specimens | 2 | 1 | 30.3 → 23.5 | 30.5 → 23.8 | 5.83 → 3.8 | 3.98 → 3.59 | 17.02 → 14.34 | 6.96 → 7.46 |
| Burst | 8 | 8 | 211.7 → 162.7 | 210.4 → 162.8 | 14.37 → 9.62 | 9.51 → 8.16 | 31.34 → 12.43 | 6.97 → 4.35 |

- Eight stages and one reader went from ten processes to three. Footprint fell 64–65%, CPU per update fell 39–66% and p95 fell 53–66%. Idle CPU was 1.79 → 0.59% and 1.17 → 0.59% of one core. The range spans two observations.
- With four stages and eight readers the eight independent terminal hosts account for much of the remaining memory. Both sweeps delivered 512/512 to those readers. The burst used eight stages and eight readers, 160 publications at a requested 10 ms interval and 1,280/1,280 deliveries per graph. Achieved rates were 67–78 Hz. Future overloaded graphs can coalesce revisions.
- The one-stage runs launch identical code and process counts. Their large timing differences make small effects unreliable. CPU changed direction across sweeps for two and four synthetic stages with one reader. The real specimen pair reduced memory in both runs. Neither sweep establishes input-to-paint latency.

### Did JSON cause the difference?

[An extra control](shared-codec.jsonl) reinserted encode, decode and canonical re-encode at seven internal edges of the same eight-stage, three-process graph. Both versions still copied validated rows. With 256 publications per run, p95 with JSON versus direct was 7.44 → 7.03 ms and 5.66 → 6.97 ms. CPU per publication was 5.00 → 5.90 ms and 4.02 → 5.42 ms. All four delivered 256/256. We found no consistent latency penalty from reintroducing JSON and observed lower aggregate CPU with it in this small control. The control omits file replacement, cross-process scheduling and notifications. The evidence supports the whole placement change. It does not isolate a dominant cost.

## Reproduce

Apple M3 Pro, 36 GiB, macOS 27.3.1, Python 3.14.8, release runner from the native prototype. [Workload](shared_cost.py) and [measurement harness](native_cost.py) use native delivery on both sides. Regular sweeps used five idle seconds with heartbeats and 64 publications at a requested interval of 100 ms. Each synthetic stage recreates 32 rows and increments each byte count. The real specimen workload uses the sample sequence and a millisecond remainder to identify terminal deliveries. Estimate wording was clarified between sweeps. Timing probes and instrumentation run separately.

The [native measurement method](NATIVE.md) applies. Process CPU includes the producer's wait of up to one second for the start flag, an extra renewal and timing writes. Summed footprint excludes the test driver and OS services. It is a snapshot and gives no peak or long-run guarantee. The runs took place on a working desktop, with concurrent development and tests. Raw logs include RSS, actual rate, clock-offset variation, p50, p95, slowest reader and delivery counts. Compare latency only for complete pairs.

Run from this directory with assertions enabled. The [first sweep](shared-results.jsonl) and [reverse sweep](shared-repeat.jsonl) are retained.

```sh
python3 -B shared_cost.py > shared-results.jsonl
python3 -B shared_cost.py --case 8 8 --count 160 --interval 10 --idle 2 >> shared-results.jsonl
python3 -B shared_cost.py --reverse > shared-repeat.jsonl
python3 -B shared_cost.py --reverse --case 8 8 --count 160 --interval 10 --idle 2 >> shared-repeat.jsonl
python3 -B shared_cost.py --case 8 1 --codec --count 256 --interval 20 --idle 2 > shared-codec.jsonl
python3 -B shared_cost.py --case 8 1 --codec --reverse --count 256 --interval 20 --idle 2 >> shared-codec.jsonl
lua allocation_test.lua
python3 -B shared_test.py
python3 -B shared_route.py
```

See the [review ledger](SHARED-REVIEW.md) for faults and remaining questions. Before changing the default, compare input-to-paint tails while a single CPU-heavy stage runs concurrently with interaction, then test recovery without external intervention.
