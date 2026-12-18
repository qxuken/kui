# Live allocation call sites on macOS

Build both unstripped release probes as described in the [comparison](../README.md).
Run from the repository root, separately from any timing or footprint tests.

```sh
python3 tools/ui-comparison/stacks/trace.py --before "$base/before" > tools/ui-comparison/stacks/attribution.csv
```

Omit `--before` to run only the current probes. Use `--kui PATH` or `--gpui PATH` to test another build. The script launches
each probe in a fresh process for each scene and starts `malloc_history` three
seconds after launch. The dashboard continues updating during capture. Only
aggregate counts go to stdout. Stack logging changes memory use and can change
allocation size classes. These are counts of live records in the tool's 1–64 byte
filter, distinct from requested Rust bytes, allocations per frame and physical
footprint.

The inverted tree runs from allocator to caller. The nearest recognizable site
gets the entire subtree. For example, a call through `ShapeLine::build` and
`ShapeWord::build` counts once under `ShapeWord::build`. Framework calls can
include OS allocations. `other` includes unmatched stacks. Compiler inlining,
symbol changes, installed fonts and OS caches can shift attribution. Compare
groups across builds when a function has been inlined.

The [repeat measurements](attribution.csv) also match `ShapeRunCache::lookup_text`
below the shaping functions. For a comparison with the initial trace, add
that column back into the shaping subtotal.

## Reading the baseline

[Before](before.csv) samples the build preceding the source and pacing changes.
Both Kui scenes had 5,270 records under `fontdb::FaceInfo::clone`. Inspecting
the callers below the allocation in the inverted tree gave 1,823 family-name
strings, 1,335 PostScript names, 1,066 family vectors and 1,046 file paths.
These were the catalog's live metadata after the [scan](../../../crates/kui-native/src/system/fonts.rs)
replaced file faces in place. The clone site does not imply two live copies.

The separate [font source](../../../crates/kui-native/src/system/fonts/source.rs)
had a smaller, removable cost. This machine had 852 source files, 712 of
which held a single usable face. The new representation removes one 24-byte
shared wrapper per file and one 4-byte index allocation per single-face file.
The interior shared object grows from 136 to 144 bytes on this build. That
accounts for 1,564 fewer live allocations and 16,480 fewer requested bytes,
before allocator rounding. Collection indices and revision checks remain intact.
