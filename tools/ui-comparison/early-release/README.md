# Rejected drawable lifetime experiment

[Final comparison](../../../docs/ui-comparison-pacing.md)

The [experimental patch](scoped.patch) drained an autorelease pool around Metal submission and dropped Kui’s reference to the drawable before requesting the next one. The final build keeps the previous lifetime. The tests used identical probe sources. The two builds shared the same counter cache, atlas, wake and font optimizations.

The [first suite](pacing.csv) and [raw launches](pacing.jsonl) compared the experiment (`kui`) with the previous adaptive buffering build (`before`) and all four other frameworks. The [longer text run](pacing-text-recheck.csv) shows the experiment as `after`. In all six matched changing-text trials the experiment had more long intervals than prior Kui, 35/2,120 versus 14/2,142 in total. [Raw text trials](pacing-text-recheck.jsonl) · [Callback counts](pacing-text-cadence.csv)

[The isolated comparison](lifetime.csv) varied only the drawable lifetime. After one warmup per build, the runner alternated build order in four pairs per scene with a 600 ms warmup and 2.7 seconds of measurement per launch. `scoped` is the experiment. `original_lifetime` is the final implementation. [Raw trials](lifetime.jsonl) · [Callback counts](lifetime-cadence.csv)

| Metric | Original lifetime | Scoped release |
| --- | ---: | ---: |
| Changing text intervals over 12.5 ms | 7/1,287 | 15/1,277 |
| Changing text updates/s | 119.52 | 118.60 |
| Changing text peak MiB | 151.59 | 151.17 |
| Unchanged text intervals over 12.5 ms | 19/1,273 | 17/1,276 |
| Unchanged text updates/s | 118.14 | 118.38 |
| Unchanged text peak MiB | 150.89 | 150.61 |

On changing text, the original lifetime produced fewer long callbacks in every pair. The small physical memory advantage of scoped release did not justify the loss of consistency. Both builds had similar p95 intervals. Results for unchanged text were mixed.

The other CSV files here retain the experiment’s phase timing, wake, memory and heap samples. The gallery in the final report uses fresh captures after restoring the original lifetime.
