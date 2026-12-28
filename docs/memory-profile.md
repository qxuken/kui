# Font fallback and Kit memory on macOS

28 December 2026 · Apple M3 Pro · macOS 27.2.1 · Rust 1.100.1 · release

C145 and C146 used the alpha.94 worktree based on `57a82bd3`, before
the concurrent core timer changes. C162 compares the later worktree
with and without the coverage filter. Font inventory and the display
affect these numbers. Sizes are MiB unless indicated.

## C145 · Which text loads the catalog?

Before C162, one missing codepoint loaded almost the entire catalog. The
shortcut symbols resolved in two faces. Neither the shortcuts nor the
Kit tour below triggered the historical 830-face result.

Each row is the median of three fresh processes with 870 catalog entries.
A native core drew two 800×600 frames at scale 2, using the default family
at size 16. The second frame appended `2` to nonempty text so the final
run needed shaping again. Counts were the same after either frame. Heap
and residency are sampled after the second.

| Text | Cached faces | Snapshot files | Faces in files | File size | Resident | Live heap | Missing glyphs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty frame | 0 | 3 | 19 | 7.02 | 0.00 | 0.55 | 0 |
| `Search 123` | 1 | 3 | 19 | 7.02 | 0.14 | 0.60 | 0 |
| `⌥⇧⌘↑↓←→` | 2 | 4 | 20 | 14.53 | 0.47 | 0.64 | 0 |
| `日本語 العربية हिंदी` | 8 | 9 | 33 | 222.54 | 1.64 | 0.78 | 0 |
| U+0378 (unassigned) | 869 | 452 | 869 | 1,330.25 | 60.30 | 12.56 | 1 |

The [native loader](../crates/kui-native/src/system/fonts.rs) can prepare
a collection containing many faces. `MEM` counts loaded sources, their
face indices and byte lengths. `FONTS` gives the catalog size, successful
[face and weight cache entries](../crates/kui-core/vendor/cosmic-text/src/font/system.rs)
and codepoint support maps. The last count was zero throughout these
proportional text samples. `RUN` reports glyph ID zero after fallback.
The resident column sums the resident pages of read-only `r--/r-x` font
mappings under `/Fonts/` or ending in `/font`. The map counts matched
the loader in each sample. All those mappings were clean.

U+0378 added 869 cache entries on the first run and zero on the second.
It still produced a missing glyph on both. The live heap grew by 12 MiB
over the empty frame. A remembered miss alone would leave the first
search and its retained memory in place. The
[fallback iterator](../crates/kui-core/vendor/cosmic-text/src/font/fallback/mod.rs)
already tries script and common families before the remaining candidates.
C162 checked whether reading the character map can save that preparation.

## C162 · Fallback after a miss

For U+0378, the first search fell from **260 to 24 ms** and a repeat
from **2.18 to 0.078 ms**. The same missing glyph remained on both
passes. None of the controls lost a glyph or changed face counts.

| Text | First shape, µs | Repeat, µs | Cached faces | Snapshot files | Live bytes after repeat |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Search 123` | 167 → 177 | 3.54 → 3.63 | 1 → 1 | 3 → 3 | 633,085 → 678,725 |
| `⌥⇧⌘↑↓←→` | 288 → 255 | 4.38 → 4.46 | 2 → 2 | 4 → 4 | 665,593 → 711,233 |
| `日本語 العربية हिंदी` | 740 → 723 | 50.1 → 54.8 | 8 → 8 | 9 → 9 | 822,607 → 868,247 |
| U+0378 | 260,117 → 24,268 | 2,182 → 78.4 | 869 → 11 | 452 → 12 | 13,163,675 → 778,329 |

Each pair shows the median before and after filtering, from five fresh
processes per configuration with 870 catalog entries. Runs alternated
which binary went first. Time sums the input's `shape_run` calls, excluding
the separate ellipsis. The repeat clears the word cache and changes
the size from 16 to 17 to bypass paragraph reuse. The input stays the same.
Timings include file access during shaping on a warm filesystem. They
exclude catalog construction. The controls cost 45,640 extra live bytes
per process for the catalog metadata. Small timing changes in these short
runs do not establish a speedup for supported text.

The [filter](../crates/kui-core/vendor/cosmic-text/src/font/fallback/mod.rs)
starts after shaping fails, at the exhaustive search following preferred
families. It checks single characters that need no decomposition,
mirroring, space substitution or nonbreaking hyphen fallback. Longer runs
retain full shaping because a cluster can resolve without a nominal match
for each character. This includes the extra `2` in the original C145 probe
if it joins the same run.

The [native source](../crates/kui-native/src/system/fonts/source.rs)
stores the offset and length of each face's `cmap`. For a deferred file
the first miss still opens it and reads that table synchronously, checking
the revision before and after. Several faces in a collection may read the
same range. Each face remembers only its most recent rejected character,
so different misses can incur this cost again. Unknown encodings, tables
over 1 MiB or a failed check leave the candidate to the normal loader.
U+0378 reduced snapshot file lengths from 1,330.25 to 220.99 MiB.
These totals include whole collections and do not measure disk traffic
or resident memory.

The [registration test](../crates/kui-native/src/system/fonts/startup_tests.rs)
puts the only valid 字 at the end of a collection after 48 Latin files.
Only the default and last files need snapshots. A separate pass starts
without the collection, misses, then adds a matching face. Both a new
size and a previously measured size now use the new face immediately
(C163). The [window tests](../crates/kui-core/tests/session.rs) check
that the displayed caret keeps its old position until redraw.

```sh
cargo test --locked -p kui-native --lib system::fonts
python3 scripts/memory-profile.py "$(mktemp -d)" --fonts
```

This mode skips the gallery and VM sampling. To run paired trials, first
use the same probe scripts on the pre-filter checkout. Pass the resulting
`$work/src/target/release/kui` as an extra argument after `--fonts` on
the filtered checkout. The driver prints medians in nanoseconds and bytes
and retains the per-process logs.

## C146 · Where does a window's extra memory go?

The window added 71.1 MiB to the median physical footprint. Graphics
accounted for 51.2 MiB and system malloc for another 14.1 MiB.
The runner's own live allocation ranges overlapped.

Three process pairs alternated which mode ran first. Both ran the
[Kit gallery](../addons/kit/app/main.lua) in light mode at 1280×860,
scale 2, with macOS shortcuts. The tour stopped feed timers, waited for
the seeded worker's 100,000 rows and 18,000 spans, visited all 15 pages
in sidebar order, returned to Overview and collected the main Lua heap.
Each move waited for the preceding view. Sampling began one second
after the tour. The native window ignored clicks and activation and used
1/255 opacity to let Metal present. It rendered 68–71 frames per run
at 2560×1720. All six processes used the same four font snapshots,
20 faces, 14.53 MiB mapped and 1.03 MiB resident. No run logged a
missing glyph or a shaping run that added more than ten cache entries.

| Median per process | Headless | Window |
| --- | ---: | ---: |
| Live bytes requested from mimalloc | 52.49 | 53.27 |
| Usable space in those live blocks | 55.54 | 56.36 |
| Live bytes in macOS malloc zones | 0.18 | 18.6 |
| Dirty pages in mimalloc regions, `vmmap` | 53.13 | 54.23 |
| Dirty pages in macOS malloc zones, `vmmap` | 0.92 | 14.81 |
| Dirty pages across all regions, `vmmap` | 56.70 | 127.72 |
| **Physical footprint** | **39.69** | **110.83** |
| ↳ mimalloc | 36.13 | 36.80 |
| ↳ macOS malloc | 1.09 | 15.19 |
| ↳ IOSurface | 0 | 34.25 |
| ↳ IOAccelerator graphics | 0 | 7.14 |
| ↳ Unmapped graphics | 0 | 9.84 |
| ↳ Other | 2.47 | 7.55 |

The first six rows are independent views of memory. The indented rows
break down the total from a separate `footprint -f bytes` sample.
Use its Dirty column and sum the `Malloc` rows for the system allocator.
Graphics includes `IOSurface` and both categories marked `(graphics)`.
The tool accounts for reclaimable pages separately. The `vmmap` totals include pages eligible
for reclamation and the system zone table reports allocated bytes
independently of whether all those pages have been touched.

Live requests ranged from 48.09 to 52.49 MiB headless and 48.76 to
53.33 MiB windowed. The median unused capacity inside live blocks was
3.05 and 3.10 MiB respectively. These observations give no evidence for
the previous one-third fragmentation estimate under today's allocator.
This short tour cannot establish how memory grows over an hour or
how much of the system heap belongs to individual frameworks.

## Reproduce

The measurements above used the 15-page gallery. The current tour
also visits Playground, bringing the count to 16. For direct comparisons
run both configurations against the same gallery revision.

On a Mac with a 2× display, Python 3.9 or newer, Cargo, `vmmap` and `footprint`, run
this from the repository root with other builds stopped.

```sh
work=$(mktemp -d)
python3 scripts/memory-profile.py "$work"
```

The [driver](../scripts/memory-profile.py) copies the checkout into
`$work/src` and instruments only that copy. Each sample gets its own
process, home and temporary directory. Keep the `log` and `vm` files for
each sample to inspect the counts and the `vmmap -wide -pages` output.
The gallery also saves `footprint`. VM reports include local paths. This system had 16 KiB pages.

The [allocator probe](../scripts/memory-probe.rs) forwards Rust's global
allocator calls, including Lua's allocations, to the runner's normal
mimalloc 2.2.4 with immediate purging. It counts live layout bytes and
asks `mi_usable_size` for each live block's capacity. The difference
measures space inside those blocks. Dirty allocator pages can also hold
metadata, free blocks and partially used pages. The probe uses
`MIMALLOC_OS_TAG=246` so its VM regions can be identified separately
as `App-Specific Tag 7` on this OS.
Apple's malloc zone table covers other allocations, including AppKit.
