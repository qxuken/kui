# Replay allocations in 1,000 C rows

28 December 2026 · Apple M3 Pro · macOS 27.2.1 · Rust 1.100.1 · F283

The [rows benchmark](../crates/kui-ffi/benches/rows.rs) and the
[allocation test](../crates/kui-ffi/tests/messages.rs) share a
[fixture](../crates/kui-ffi/tests/support/spec_rows.rs). Each row has a
distinct accessibility label, a hover background and an entrance opacity.
The image case shares one registered pixel. The keyframe case adds two
opacity stops and a scale transform. Each memo holds all 1,000 rows.
After four warm-up frames the fixture checks replay and rendered output.

## Results

Allocation counts are per frame on the calling thread. The test counts
begin, build and finish separately on three more frames. The timings use
a separate binary without the allocation counter and cover the whole frame.

| Frame | Allocations before | After | Before, µs | After, µs | Change |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fresh boxes | 3,200 | 0 | 396.4 | 260.5 | −34.3% |
| Replayed boxes | 0 | 0 | 213.9 | 215.0 | +0.5% |
| Replayed images | 3,000 | 0 | 275.2 | 234.9 | −14.6% |
| Replayed boxes with keyframes and scale | 12,000 | 0 | 520.2 | 348.1 | −33.1% |
| Existing C log rows | — | — | 695.6 | 678.4 | −2.5% |
| Existing replayed components with retained props | — | — | 724.3 | 707.5 | −2.3% |

Box replay already recovered all four property groups before this change.
Treat the small differences in that row and the two existing benchmarks
as inconclusive. The last component run was slower, at 753.6 µs versus
713.4 µs. The four new cases each had zero allocations, reallocations
and frees across all three warm frames after the change. This only covers
the fixture. Fresh messages, long tracks and changed text can still allocate.

## What changed

- Fresh builds used to reclaim 256 boxes per group and 32 labels per
  length bucket. The [thread-local pool](../crates/kui-core/src/spec/storage.rs)
  now carries up to 1,024 boxes per group and 1,024 short names in total
  into the next build. Lookup examines at most 32 candidates. Finishing
  drops every unused label and trims unused boxes back to 256 per group.
  The vectors can retain their backing capacity.
- The [journal](../crates/kui-core/src/runtime/replay.rs) now recovers
  storage for images, canvases, fragments, strokes, polygons, paths and
  editors. Each retained non-box specification adds four spare pointers
  and an optional index. Replay checks the node key and leaves trees
  retained for exits intact. It restores the original declaration before
  resolving hover, accessibility, transforms and animation.
- Keyframed boxes used 11,000 allocations in build. Each row copied its
  stop vector and transform, then allocated two offset lists and seven
  slot tracks, even for slots without stops. Replay now reuses the nested
  buffers. The [short tracks](../crates/kui-core/src/keyframes.rs) hold
  four entries inline, including any implicit endpoints. The five tracks
  sampled together can carry 400 bytes of inline stop data per call.
  Longer tracks spill to the heap.
- A trace of the remaining 1,000 allocations in finish led to
  [hit testing](../crates/kui-core/src/runtime/emit.rs). A transformed
  hit region now overwrites the previous slot's 44-byte transform and
  inner clip together. A region with no transform drops the old one.

## Reproduce

The comparison used an alpha.94 worktree based on `57a82bd3` after the
previous backlog batches, before the parallel F284 layout changes.
Build the same benchmark and test fixture on both sides with matching
layout code. The allocation test prints all counts before asserting
zero, so the earlier implementation will fail that assertion.

```sh
export CARGO_PROFILE_BENCH_DEBUG=0 CARGO_BUILD_JOBS=4
cargo test --locked --profile bench -p kui-ffi --test messages -- warm_spec_rows --nocapture
cargo bench --locked -p kui-ffi --bench rows --no-run
```

Save the two executables Cargo reports. Once builds are idle, run each
with the following arguments, in three pairs, reversing the order for
the middle pair. The table gives the median of the three run medians.

```sh
"$binary" --bench --color never --sample-count 64 --sample-size 12 \
  'spec_rows|ffi_rows_1k$|ffi_components_1k_replayed_props_kept$'
```
