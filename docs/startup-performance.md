# Native startup measurements

14 December 2026 · Apple M3 Pro · 36 GB · macOS · Metal

The earlier 4.2 ms Kawoosh startup regression did not repeat across 56 fresh pairs. The largest repeatable cost shared by the two apps was preparing the installed font catalog. Grouping work by file and limiting concurrency to four workers saved a median **23.30 ms** through Kawoosh's first headless frame and **14.36 ms** through Carnet's first native frame in paired launches. Kawoosh also benefits from faster loading of its bundled fonts.

## Rechecking the 4.2 ms difference

The [earlier app audit](app-performance.md#kawoosh-recheck) recorded a 4.218 ms median increase from 20 paired Kawoosh launches. Thirteen pairs got slower, with changes ranging from −28.9 to +28.4 ms. The earlier probe included font loading, application setup and the first headless frame in one interval.

The new comparison rebuilds [before PR 90](https://github.com/qxuken/kui/tree/f3fccf7b) and [after the merge](https://github.com/qxuken/kui/tree/bc3f7ccb) at the same paths. Kawoosh and Carnet each ran as fresh processes with isolated home and data directories. The driver alternated launch order in pairs. App release builds used Rust 1.100.0, 16 codegen units and LTO off. These measurements include OS scheduling and use the machine's existing filesystem and shader caches.

| Interval | Pairs | Before p50 / p95 | Merged p50 / p95 | Paired median change |
| --- | ---: | ---: | ---: | ---: |
| Kawoosh through first frame | 24 | 84.06 / 92.83 | 84.35 / 102.26 | +0.68 |
| Kawoosh Core setup | 24 | 36.03 / 44.52 | 36.09 / 42.73 | −0.48 |
| Kawoosh bundled fonts | 24 | 14.41 / 15.07 | 14.76 / 16.24 | +0.24 |
| Kawoosh first frame alone | 24 | 6.51 / 6.96 | 6.59 / 7.91 | 0.00 |
| Carnet runner through first frame | 10 | 193.46 / 225.91 | 199.11 / 223.34 | +6.40 |
| Carnet including document setup | 10 | 209.07 / 254.28 | 215.20 / 252.76 | +0.32 |

Kawoosh was slower in 13 of 24 pairs. Median paired changes were −0.45 and +1.15 ms depending on launch order. For Carnet the runner interval moved by +7.69 and −7.66 ms depending on order. Its median paired changes for Core, GPU setup and first-frame work were +0.20, −0.14 and +0.10 ms. The remaining interval includes native window creation and event-loop scheduling.

A second block of 32 Kawoosh pairs reversed the change to −0.63 ms. Across both blocks the median paired difference was −0.36 ms, with the merged binary faster in 30 of 56 pairs. The first frame alone changed by −0.05 ms. A control launched the exact same merged binary twice per pair. Its median difference was +0.94 ms, with individual differences of at least 4.218 ms in either direction in 5 of 24 pairs. The data does not isolate a cause for the earlier difference. Carnet's 12-pair repeat also reversed direction to −3.40 ms for the runner interval.

## Changes measured against the merged code

We repeated the merged baseline beside the optimized build to control for machine load. The tables pool two alternating blocks per app. Catalog preparation is part of Core setup. The probes recorded phase markers in disposable source copies. The merged build also emitted one diagnostic line splitting catalog validation from source creation. Each row reports the median and nearest-rank p95 of individual launches in milliseconds. The change is the median of differences within pairs. It can differ from subtracting the two medians. Component medians need not add up to the total.

### Kawoosh

Kawoosh `c61d5940` opened the same 558,890-byte Rust fixture with 10,000 functions at 1100 × 760. The timed section runs from fixture setup inside the test through the first call to `Drive::frame`. It uses the original headless probe's font setup, Lua extension, store and configuration. There is no native window, GPU submission or wait for completed syntax highlighting. The bundled-font phase includes loading the 32 Iosevka faces and selecting the family. The probe checks that selection before the frame. The first settings sync resets the editor to generic monospace because the probe leaves `bundled_font` unset. This preserves the earlier workload. File loading, Lua and configuration are app work. Core setup includes the installed font catalog.

| Interval | Merged p50 / p95 | Optimized p50 / p95 | Paired change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Through first frame | 84.28 / 101.54 | 60.49 / 66.74 | −23.30 | 48 / 48 |
| Core setup | 35.62 / 50.29 | 21.37 / 23.99 | −14.22 | 48 / 48 |
| Installed-file discovery and parsing | 13.59 / 18.12 | 13.55 / 15.31 | −0.02 | 25 / 48 |
| Installed catalog preparation | 17.61 / 24.94 | 3.67 / 4.49 | −13.96 | 48 / 48 |
| Bundled fonts | 14.55 / 15.83 | 5.25 / 5.74 | −9.44 | 48 / 48 |
| File and app setup | 2.54 / 2.82 | 2.50 / 2.82 | −0.05 | 29 / 48 |
| Lua | 14.57 / 15.63 | 14.60 / 15.64 | +0.07 | 20 / 48 |
| Store and configuration | 10.30 / 10.65 | 10.25 / 10.73 | −0.03 | 26 / 48 |
| First frame alone | 6.65 / 7.58 | 6.57 / 7.35 | −0.03 | 27 / 48 |

The two 24-pair blocks saved 22.87 and 24.35 ms at the paired median. All measured Kawoosh launches emitted 2,039 first-frame quads. The trial recorded 2,517 fewer allocation or reallocation requests and 352,739 fewer requested bytes at the paired median on the driving thread. The workers allocate on other threads, so those counts cannot establish a reduction in total process allocations.

The shipping Kawoosh launcher also enumerates shipped families from the files, retains its bundled family and configures additional fallbacks. Its full launch time may differ. The [follow-up comparison](#bundled-family-names-in-one-pass) tests skipping that second metadata pass.

### Carnet

Carnet `4e1c333` used its native performance runner with the 15,847-byte Markdown fixture, 20 tables, window mode and a translucent 1100 × 740 window at scale 2. The disposable runner closed after recording two frames. App setup covers the temporary store and document preparation before the runner clock starts. The first-frame interval combines the runner's first input-sampling timestamp and its first frame's recorded total work, including acquire and submission. The timestamp of the second frame supplies an independent check on how soon the runner works again. Physical presentation needs a separate display trace.

The first launch on the pre-merge build spent 409 ms in GPU setup. Three immediate repeats measured 5.85, 6.15 and 6.21 ms. These exploratory launches are separate from the paired runs. There was no attempt to purge system caches or estimate a fresh machine's shader compilation cost.

| Interval | Merged p50 / p95 | Optimized p50 / p95 | Paired change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Runner through first frame | 196.87 / 212.43 | 184.62 / 198.56 | −14.36 | 22 / 24 |
| Including document setup | 213.18 / 227.55 | 201.56 / 217.39 | −11.35 | 23 / 24 |
| Core setup | 31.85 / 32.45 | 13.90 / 17.85 | −14.51 | 24 / 24 |
| Installed catalog preparation | 18.30 / 20.15 | 3.75 / 4.01 | −14.52 | 24 / 24 |
| GPU setup | 5.34 / 5.45 | 5.31 / 6.17 | −0.05 | 15 / 24 |
| First-frame work | 12.33 / 24.35 | 12.37 / 12.83 | +0.08 | 7 / 24 |
| Second frame start | 256.74 / 265.09 | 241.86 / 261.98 | −11.64 | 21 / 24 |

The two 12-pair blocks saved 15.77 and 8.63 ms at the paired median for the runner. Core setup was faster in every pair. All paired launches reported 44 laid-out cells. First-frame work alone was 0.08 ms higher at the paired median. The gain came before that work. Window creation and event-loop scheduling remain worth timing separately.

## Why the font work changed

The native loader used to validate each face through a separate call to `fontdb::Database::with_face_data`. For a file-backed collection, each call reopens and maps the same file. Catalog preparation also opened each file again for its revision. The new pass groups faces by path and checks each index against the same bytes. Path metadata gives the revision. The existing lazy source still checks the revision of the opened file and validates its private snapshot before handing bytes to the shaper. The original database order still determines family matching.

An isolated prototype varied worker count for the installed catalog and the bundled directory. Each row gives medians over ten processes. The 32 bundled files occupied 217 MiB on disk. Every variant found 387 installed families and added 32 faces. The experiment used the same isolated home. Background compilation was active, so use the app comparisons above for the end-to-end effect.

| Variant | Catalog ms | Bundle ms | Total ms | Process CPU ms | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original | 52.81 | 16.92 | 70.30 | 67.81 | 10.31 |
| Grouped, one worker | 38.98 | 16.34 | 55.59 | 53.76 | 10.27 |
| Grouped, two workers | 35.19 | 9.75 | 46.76 | 57.50 | 10.27 |
| Grouped, four workers | 34.34 | 7.50 | 43.03 | 66.97 | 10.24 |
| Grouped, eight-worker cap | 32.39 | 6.88 | 39.80 | 70.76 | 10.34 |

Four workers including the caller limit concurrent file opens and snapshot writers. The higher cap saved another 3.2 ms in this probe and cost 3.8 ms more CPU time. Small batches run on the caller. The loader budgets one worker per 64 catalog files or eight bundled files, rounding up and respecting available parallelism. Snapshotting bundled files costs more per file than checking the installed catalog. Worker creation failure falls back to the caller.

## Checking the reviewed code

The app tables above predate the final cache fix and the fast path for small batches. Loading a directory could leave a family token on its fallback. Even after a token refresh, a missing glyph measured before registration could retain its old width. The session now clears its word cache when faces change, and each window refreshes its shaped text on the next frame. A regression test measures the glyph at 10 px, then 14 px when a fallback becomes available, then 10 px again after removal.

The standalone probe compared `bc3f7ccb` with the reviewed code using Rust 1.99.1 release builds. Each block used 20 alternating pairs of fresh processes with isolated homes. The second workload explicitly renders its line in `.IosevkaNavcon` after loading the 32 files. All runs found 387 initial families and drew 15 quads by default or 16 with the bundle. The timer starts just before session creation and ends after the first headless frame.

| Workload | Merged p50 / p95 ms | Reviewed p50 / p95 ms | Paired change ms | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Default, first block | 37.75 / 54.18 | 23.76 / 38.73 | −14.23 | 19 / 20 |
| Default, repeat | 44.06 / 51.77 | 29.68 / 39.07 | −13.35 | 20 / 20 |
| Iosevka, first block | 53.61 / 373.48 | 29.94 / 163.13 | −23.82 | 20 / 20 |
| Iosevka, repeat | 58.45 / 67.25 | 31.56 / 46.25 | −26.12 | 20 / 20 |

The first four bundled pairs had unusually long file preparation times on both builds. The first pair spent 448 and 154 ms loading fonts. The table includes those runs. Their cause is unknown. The repeat's median bundle phase took 15.65 and 5.39 ms. The paired change in frame work alone was −0.063 ms with the bundle and +0.002 ms with default fonts.

## Bundled family names in one pass

28 December 2026 · C161 · Apple M3 Pro · macOS · headless

[`Core::load_fonts_dir_with_families`](../crates/kui-core/src/runtime/resources_api.rs)
returns the number of usable faces and their sorted, unique primary
family names. Counting a collection's faces separately preserves the
old count. A family can be both installed and bundled, so subtracting
the pre-load catalog would miss names. Localized aliases still resolve.
The existing `load_fonts_dir` skips collecting the names.

For this comparison a disposable checkout of Kawoosh at `5de28d40`
included the working tree's tracked edits. A single release binary
selected either the old directory load plus a second fontdb scan or
the new API. Both kept the LFS checks, Iosevka choice and fallback
setup. The live Kawoosh checkout was unchanged.

Two blocks of 32 pairs alternated launch order with a fresh home for
each process. Both used the same 558,890-byte Rust fixture and
`--headless --no-config --size 1100x760 --scale 1 --light`. The font
interval covers the full `load_fonts` call. The second timer runs from
entry to the headless command through the first completed turn.

| Interval, ms | Old p50 / p95 | New p50 / p95 | Median paired change | New faster |
| --- | ---: | ---: | ---: | ---: |
| Bundled font setup | 58.59 / 316.40 | 59.05 / 380.65 | −3.89 | 38/64 |
| Through first frame | 243.81 / 1167.95 | 232.21 / 1211.63 | −7.14 | 39/64 |

All 176 launches, including 24 earlier exploratory pairs, returned
167 faces and the same 18 family names and drew 1,429 quads. The new
API eliminates the second scan. The timings do not establish a startup
speedup. Background linking and system scans overlapped parts of the
runs. The median font difference changed from −9.94 ms to +0.31 ms
when launch order reversed. Repeat on an idle machine before using a
time saving in a performance estimate.

## Repeating the checks

Use the [startup probe](../scripts/startup-cost.rs) from the repository root. It launches ten fresh native processes and prints microseconds per stage, faces added, families visible and first-frame quads. The session includes the first installed-font scan. The optional directory and family exercise the bundled-font path. The timer excludes process creation, printing and final family enumeration. Use separate target directories for different revisions.

```sh
cargo xtask startup-cost
cargo xtask startup-cost /path/to/IosevkaNavcon .IosevkaNavcon
cargo test --locked -p kui-core --test fonts --test tokens --test named_family
cargo test --locked -p kui-native --lib system::fonts
```

The [Core test](../crates/kui-core/tests/fonts.rs) exercises a family token declared before its font directory is loaded. The [native tests](../crates/kui-native/src/system/fonts/startup_tests.rs) check mixed collections, rescans, multiple weights and use after the original files disappear. Timing stays in the benchmarks.

### Paired app launches

The [app driver](../xtask/src/startup.rs) generates both fixtures, alternates the two executables and saves a log per process and a `pairs.csv` with signed deltas. It reports the three medians in milliseconds. Replaying the recorded inputs through this driver reproduced all 48 Kawoosh and 24 Carnet pairs. The historical phase and allocation columns used additional instrumentation in the disposable builds.

Use disposable copies of Kawoosh `c61d5940` and Carnet `4e1c333` on a graphical desktop. In each root Cargo manifest, replace the pinned Kui dependencies with paths to the corresponding crates of the revision under test. Set `CARGO_PROFILE_RELEASE_LTO=false` and `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`. Build twice with the same app source paths, keeping a copy of each executable. Keep the app trees present while measuring because the Kawoosh probe loads fonts relative to its manifest.

For Kawoosh, append this test to `kawoosh/tests/perf.rs` to reuse its existing `load_fonts` and `Drive` helpers. Build with `cargo test --release -p kawoosh --test perf --no-run` and use the printed test executable.

```rust
#[test]
fn frame_probe() {
    let start = Instant::now();
    let path = std::env::var("KAWOOSH_PERF_FILE").unwrap();
    let mut app = Kawoosh::from_file(std::path::Path::new(&path));
    let mut drive = Drive::new(1100., 760.);
    load_fonts(&mut drive, &mut app);
    assert!(app.face.id.is_some());
    drive.extension("lua", app.attach_lua().unwrap()).unwrap();
    app.open_store(None);
    app.load_config();
    drive.frame(&mut app);
    let total = ms(start);
    let quads = drive.core.drawn().0.quads.len();
    eprintln!("startup total={total} quads={quads}");
}
```

For Carnet, insert `if self.seen >= 2 { self.finished = true; }` just before `if self.finished {` in `src/app_native_perf.rs`. Build with `cargo build --release -p carnet`. The driver reads the first two rows of the native performance recording.

```sh
cargo xtask startup-apps kawoosh /path/to/perf-before /path/to/perf-after target/kawoosh-pairs --pairs 48
cargo xtask startup-apps carnet /path/to/carnet-before /path/to/carnet-after target/carnet-pairs --pairs 24
```
