# Preliminary memory trials

These measurements are from an intermediate build. It used two drawables while idle, deferred all idle acquisition until the next request and selected the shader in a second pass through the display list. The [final study](../../../docs/ui-comparison-residency.md) reports the subsequent complete rerun with delayed spare prefetch and a single pass.

- [All builds and scenes](residency.csv) and [individual launches](residency.jsonl)
- [Two-build CPU recheck](residency-recheck.csv) and [individual launches](residency-recheck.jsonl)
- [Changing labels](residency-memory.csv) and [idle memory](residency-idle.csv)
- [Worker wakes](residency-wake.csv), [changing-label phases](residency-phases.csv) and [repeated-label phases](residency-repeat-phases.csv)

The preliminary suite took screenshots after timing. The gallery retains the final captures. In all datasets here, `before` is the preceding direct Metal release probe.
