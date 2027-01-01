# Can the result of a panel be another panel's input?

For the next experiment see [specimen transforms and event delivery](TRANSFORMS.md). This report covers the earlier polling prototype.

**Yes for a subset of one ordered collection.** The planner now feeds an unmodified reader. Two independent builders invented a herbarium capture stream and an interactive moment scrubber. Their first connection required zero edits outside their two directories. The scrubber could itself sit in the middle. We tested two different orders and obtained two meaningfully different results.

## Try it

From the repository root, with the release runner installed under target/release, run this on macOS.

```sh
cd experiments/gui-pipes
python3 -B run.py --producer new-source/source.lua --via holdout/panel.lua --via new-sink/panel.lua --workspace ../../target/derived-pipes-demo
```

A headless synthetic source and four separate native windows form the chain.

1. In Activity, pin eight arrivals. Click a bar to toggle one attempt. A pin holds a copy while the scanners keep producing new batches.
2. In Stage 1, change the planner to 100%. This passes every known cost, including a measured zero. The label scans with unknown costs drop out.
3. In Stage 2, choose Previous and Up to 1. Reader 1 shows all remaining captures at that instant and the nearest available instant on each side. Changing focus within a tie never splits the tie.
4. Pause Stage 1. The reader clears. Resume starts a new downstream session. Hold resets to following the latest moment. Removing a held ID within a continuing session instead yields an empty selection until that ID returns or the user chooses Latest.
5. Save copy in Activity to keep the chart selection. Reopen with `python3 -B run.py --input saved --workspace ../../target/derived-pipes-demo --via new-sink/panel.lua`. The copy contains the rows, not the pipeline, planner settings or focus.

For the original Harbor experiment run `python3 -B run.py --via holdout/panel.lua`. For the raw museum feed without a chart or planner run `python3 -B run.py --producer new-source/source.lua --input source --consumer new-sink/panel.lua`. Use only trusted modules and synthetic data. Separate local processes do not restrict file access.

## What changed

There are two extension points in [the frozen ports](PORTS.md). A provider returns an ordered window. An intermediate consumer optionally returns scoped keys through `C.select(state,cut)`. The [planner](holdout/panel.lua) added six lines. Its optimizer stayed intact. The [host](host.lua) keeps the input and reconstructs a subset in input order. A panel cannot use the selector result to invent rows, change quantities, promote partial coverage or retrieve discarded rows. Anyone running arbitrary local Lua still has ordinary OS access. This validation enforces composition semantics for cooperative code.

For a fixed input, equivalent sets suppress new publications. A corrected measurement under an unchanged ID must still propagate on a new input revision. Empty is data. A selector returning invalid keys withdraws output. Pause, outage and rejection are separate from an empty selection. Paths contain projection names and input revisions, bounded to 384 bytes. Stream identity lives in the envelope. A reader that missed a whole pause still resets on the next publication. An outage never observed by a publisher or reader is undetectable.

## Frozen comparison

| Revision | What it fixes in time |
|---|---|
| `f51c3331` | Interface, provider adapter, selection host, planner hook, reference fixture, launcher and initial checks before either builder started. |
| `42111c92`, `1f516013` | Each builder's choice and falsifier before its implementation. Read the [source brief](new-source/TASK.md) and [sink brief](new-sink/TASK.md). |
| `2ebf78c0`, `8ca0c70b` | Independent [producer](new-source/source.lua) and [consumer](new-sink/panel.lua) with their tests. Six new files total. |
| `33809e97` | Added only the [native comparison](trial.py). A fresh archive passed all 44 original runner invocations, the source replay and the sink suite. |
| `29d57b97` | Internal repairs and additional checks after review. The public function shapes are unchanged. Includes a keyboard change to the scrubber, stronger source tests, inspector size display and interruption clarifications. |

Both builders got fresh contexts. They saw the public contract and SDK, the consumer also had the neutral fixture. Each could use the launcher with a reference peer. They had no assignment to integrate with each other. Their choices were constrained to ordinary occurrence data and an interactive consumer with an output. The producer was asked for changing membership, diverse categories and both known and missing byte costs. The task domains were their own. Audit with `git diff --name-only f51c3331 8ca0c70b`. Nothing in the existing Kui viewer, Kit or Harbor changed.

| Initial native input | Source | Follow 8 | Planner 50% | Latest visible moment |
|---|---:|---:|---:|---:|
| Harbor | 20 | 8 | 5 | 5 |
| Neutral fixture | 12 | 8 | 4 | 1 |
| Herbarium | 32 | 8 | 3 | 1 |

These are first samples. Harbor's startup scans share one observation time. The scrubber has no useful choice among them. On the first herbarium cut, planner then scrubber returned **D-11**. Reversing the same stages yielded **zero**. The newest moment had only one known size. Half of that size could not pay for the scan. At 100%, Previous and Up to 1 produced D-10, M-10, D-11, M-11 and M-12. Order matters even with compatible types. Adjacent visible instants can also be far apart after filtering.

The original inspector hid sizes. This was an actual failure for the operator's goal despite successful transport. It now distinguishes unknown size, 0 B and positive amounts. The data still cannot say why a capture left the window, supply the image, or express a specimen relationship. Likewise an empty planner result, missing held occurrence and empty source look identical to the last reader if all are valid empty cuts.

## Costs and evidence

One local release probe per implementation, 100 source publications about 211 ms apart, 32 rows, all-pass intermediates and a terminal model tap. The three depths ran concurrently. Times start just before atomic replacement and end when the observer sees the tap file. They include observation overhead and exclude chart, GPU and display. Percentiles use only received revisions. Idle CPU is summed process time as a percentage of one core over about four seconds with one heartbeat per second. The observer adds work.

| Intermediate panels | Original received | Original p50 / p95 ms | Original idle CPU | Revised received | Revised p50 / p95 ms | Revised idle CPU |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 100 | 77.8 / 149.4 | 2.22% | 100 | 19.3 / 30.5 | 5.41% |
| 1 | 100 | 104.4 / 172.7 | 2.71% | 100 | 34.4 / 53.9 | 7.63% |
| 4 | 92 | 501.4 / 710.8 | 4.43% | 100 | 86.0 / 124.0 | 14.27% |

The original host dispatched every 150 ms. The revised bridge checks file contents every 25 ms and dispatches on change or heartbeat. This buys a faster demo at a steep idle cost. Polling phase matters. Fewer than 100 deliveries is permitted for replacement values. These are exploratory runs with no claim of burst reliability or general speedup. A production candidate should wake on publication and bound outstanding work per reader. Do not promote file polling to the platform.

## Reproduce

Run from this directory with Lua 5.4+ and Python 3. The performance probe uses macOS ps. The live failure probe suspends and terminates only its own test processes.

```sh
for f in test.lua subset_test.lua holdout/test.lua new-source/test.lua new-sink/test.lua; do lua "$f" || exit 1; done
for f in check.py trial.py faults.py concurrent.py flow_test.py; do python3 -B "$f" || exit 1; done
python3 -B poll_cost.py --delivery poll
```

The reviewed suite passed 15 original native cases, 46 matrix cases and 8 fault cases. It also passed the original concurrent test and [two live stages](flow_test.py) with correction under unchanged IDs, withdrawal, anchor loss, a suspended reader, pause, recovery and forced producer death. Plain Lua checks cover 1,255 exhaustive planner comparisons, 180 source snapshots and 100 scrubber fixture replacements. See [the 20 reviewer roles](HATS.md).

The result supports a bounded, reusable selection primitive. The general [product trial](../../docs/kui-composition-trials.md) stays open. No protected grants, cross-host portability, user study or incumbent comparison. The next test should make an independent consumer ask for something that cannot be a subset, such as grouping attempts by specimen. First see whether an ordinary new producer is enough before adding transforms to the contract.
