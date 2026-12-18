# Why idle RSS differs

[First three pairs](before.csv) · [Four-way comparison](after.csv) · [Collector](idle.py)

## Reproduce on Apple silicon

Build the two release probes and preserve the prior Kui binary as described in
the [desktop comparison](../README.md). Start from `tools/ui-comparison`.
Substitute that saved executable for `$before`. Leave all wgpu environment
options at their defaults.

```sh
python3 rss/idle.py --before "$before" --eager --rounds 4 > local-idle-rss.csv
```

Each process runs the idle scene for three seconds before `ps` samples
RSS, then `vmmap -wide -pages` enumerates mappings and `footprint` samples
dirty and clean memory. Launch order rotates so each build runs in every
position. Only one probe runs at once. The 16 KiB page count comes from
`vmmap`. The load address identifies the executable's own `__TEXT` segment.
This includes machine code, constants and unwind information. The clean
`__TEXT` column uses the separate `footprint` reading. The global residency
of all system libraries in `vmmap` would overcount shared cache pages.

Each CSV row preserves the view count through probe termination. OS redraws
can raise it. The first baseline Kui window had 43 callbacks, all in the
first 627 ms. The other two had three each. The measurements retain all
three. The first pairs used the equivalent shell invocations and the same
parser. Their RSS values are from `ps`, as in the four-way comparison.
An additional verbose footprint sample on each baseline executable found
64 KiB of clean executable pages in libMetalMetricsInterpose and 16 KiB in
libobjc-trampolines outside each main executable.

## Interpreting the counters

* RSS is the process's resident memory. The physical footprint is the
  system's memory charge, including graphics allocations. These counters
  use different accounting. The table's columns do not add to RSS.
* Default zone live and fragmented bytes come from the allocator table at
  the end of `vmmap`. Fragmentation is the difference between dirty plus
  swapped pages and live bytes. It includes unused parts of pages that also
  hold live allocations. The samples cannot establish how much is
  immediately reclaimable.
* `before` is the previous release and `kui` is the candidate. `eager` runs
  the **same candidate binary** with `WGPU_VALIDATION_INDIRECT_CALL=1`.
  This asks wgpu to build its indirect command validation pipelines even
  for the private Metal runner, whose command stream uses direct draws.
  This experiment keeps the other code changes and the displayed scene
  constant. GPUI uses its own ordinary Metal path throughout.

Before the change, the median idle RSS gap was 1,936 KiB. Kui had 4,192 KiB
more executable pages resident and 2,471 KiB more fragmentation in the
default allocator zone, despite holding 1,119 KiB less live data in that
zone. Its dirty IOAccelerator charge was 2,864 KiB lower.

## Isolating the shader compiler

These are medians in KiB from four rotations of the uninstrumented probes.
The candidate is the direct-draw pilot. Other runtime edits can change
the final release figures.

| Metric | Previous Kui | Kui | Same Kui with eager validation | GPUI |
| --- | ---: | ---: | ---: | ---: |
| RSS | 96,560 | 95,440 | 96,512 | 94,776 |
| Physical footprint | 38,337 | 38,305 | 38,257 | 39,545 |
| Executable resident `__TEXT` | 6,960 | 5,760 | 6,928 | 2,752 |
| All clean `__TEXT` | 7,040 | 5,840 | 7,008 | 2,832 |
| Dirty Malloc Small | 13,688 | 13,688 | 13,648 | 12,248 |
| Default zone live | 8,508.5 | 8,402 | 8,562 | 9,684.5 |
| Default zone fragmentation | 4,958.5 | 5,081 | 4,854 | 2,419.5 |

Restoring the eager pipelines cost 1,072 KiB of RSS and 1,168 KiB of
resident executable pages at the median. Physical footprint differed by
only 48 KiB in the opposite direction. Avoiding the shader compiler
during startup explains most of the RSS improvement. The remaining
664 KiB RSS gap to GPUI is smaller than the gap between the executables’
resident pages. The two processes also differ in framework use and
allocator fragmentation.

### Which code was on those pages?

[Page attribution](pages.csv) comes from separate instrumented builds.
The Rust 1.100 artifact layout here uses `target/release/build`. Prepare
fresh release builds of the standard probes first. The helper script
uses the newest release libraries for each probe, so run it before
building alternatives with other features.

```sh
out=$(mktemp -d)
bash rss/build.sh "$out"
python3 rss/pages.py "$out/probe-kui" "$out/probe-gpui" > local-pages.csv
```

The [helper](pages.c) runs in a temporary copy of each probe. At three
seconds it asks macOS for the code-signature validation marks on its own
executable segment. The [analysis](pages.py) starts each trial from a
fresh backing file so previous launches do not leave marks on it. In
these three launches the marked page counts exactly matched `vmmap`’s
resident page counts, 360 on Kui, 436 on eager Kui and 173 on GPUI.
These counters can diverge on other machines, especially under memory
pressure. Treat this as evidence of which pages were touched.

For each marked page the analysis apportions space between successive
demangled `nm` symbol addresses within the `__text` section. The first
recognized Rust namespace gets that range. This includes alignment gaps,
generic specializations and cold instructions sharing the page. The
other sections of `__TEXT` count as data or metadata. These figures
estimate the code occupying pages and cannot identify executed functions.

The eager build had 1,088.5 KiB of Naga-associated symbols on marked pages.
The same binary with the direct-draw configuration had 140.3 KiB. That
difference accounted for 78% of the 1,216 KiB reduction in marked pages.
Data and metadata accounted for a further 192 KiB.
