# Performance

See [Uploading changing 1080p frames](stream-upload.md) for separate staging and submission measurements.

See [Font fallback and Kit memory on macOS](memory-profile.md) for the native font loader, allocator and graphics measurements.

See the [December 2026 frame measurements](frame-performance.md) for replay density, unchanged editor accessibility reads and texture preparation.

`cargo bench -p kui-core`, measured 2026-09-28 on an Apple M3 Pro MacBook Pro
(macOS 27.0, rustc 1.98.0, release, steady-state warm caches — full frame:
build + layout + emit) for the `frame` rows, by the alpha.22 pre-tag
`scripts/bench-check.sh` run against the alpha.21 tag (worst guarded
spread 6.2%; five rows whose two runs disagreed by more than 5% —
`frame_1k_curves`, `copy_1080p_frame`, `update_image_1080p_and_frame`,
`frame_10k_rects_all_transitioning` and `list_100k_rows_virtual` — keep
their earlier numbers; `replay_a_full_depart_store` and
`drop_1k_rows_declaring_exit` moved with the exit budget, 512 to 4096
nodes, not with the code that replays it; the alpha.15 refresh of 2026-09-16 was the
first since the OS moved from 26.6.2, under which the 2026-09-15 numbers
were taken — alpha.13's own code read ~9% slower here, so the table's
absolute numbers moved with the OS and not the code); the `long_line`
rows are from the same day's `KUI_BENCH=long_line` run against alpha.21
(flat within noise), the `stream` and
`cells` rows from 2026-09-07, not re-run. The suite was run twice back to back and the second
run read; most rows reproduce to within ~3% that way. Two do not:
`frame_10k_rects_all_transitioning` and `frame_10k_rects_all_declaring_exit`
disagree with themselves by 5–6% run to run where every other row holds to
~3%, so their medians below should be read as **±10%**, not as three
significant figures. Nothing separated the passes — the same binary on mains
and on battery agrees to within 1%, and every other row held steady across all
of them. Measuring a row alone after an idle also reads lower than measuring it
inside the whole suite (`frame_10k_rects` ~715 µs against ~725 µs), so these
are the numbers the command above gives, which is the point of quoting them.
The grid benches all go through the same builder at 1920×1080 and differ only
in which props are switched on, so the difference between two of them is what
that prop costs.

Every median below came from a default release build: 16 codegen units,
where how a crate is split, and so what rustc inlines, follows its symbol
hashes, and the crate's version is in those hashes. A version bump alone
moves the cheap rows by luck. On the Windows machine the alpha.55 release
commit, nothing but version strings, read `deep_nesting_64_levels` 25%
slower and `list_10k_rows_virtual` 15% slower than the commit before it,
and built with one codegen unit the two agreed within 1%. So read a row
against another row of the same run, not against a row of a table taken
at another version. `cargo xtask bench-check` has built both its sides with one
unit since 2026-10-11, after the alpha.55 tag, and the table it prints is
in one-unit medians, which on the Windows machine read a few percent
under a lucky 16-unit build's: one unit inlines more.

| bench | what it holds | median |
|---|---|---|
| `frame_1k_typical` | 32×32 grid, every 8th cell a label, every 4th clickable — a "typical app" frame | ~123 µs |
| `frame_1k_typical_with_100_floats` | the typical frame with a hundred tooltips floating over it every frame — what a hundred layers on the float stack cost at rest (ADR 0023) | ~151 µs |
| `frame_10k_rects` | 100×100 plain rects, nothing switched on | ~742 µs |
| `frame_10k_rects_with_text_and_hits` | the same grid plus 1.2k texts and 2.5k hit regions | ~1.24 ms |
| `hover_over_10k_regions` | the cursor moving between two cells of the 10k-region frame, so the hovered node changes every move and the scan runs to its end (ADR 0026) | ~3.67 µs |
| `frame_10k_rects_with_access_tree` | that frame with `core.access_tree()` derived after it — what a frame costs while assistive technology is attached | ~1.39 ms |
| `frame_10k_rects_with_shadows_and_opacity` | the plain grid with only the paint props on: every cell casts a shadow under a faded root | ~827 µs |
| `frame_10k_rects_square_clip` | the plain grid with every row clipping, so all 10k cells inherit a clip | ~848 µs |
| `frame_10k_rects_rounded_clip` | the same with a radius on every clipping row, so each cell pays the per-corner intersect | ~845 µs |
| `frame_10k_segments` | 10k one-segment `line` floats — the same 10k quads as `frame_10k_rects`, so the gap between the two is what a segment costs over a box | ~846 µs |
| `frame_1k_curves` | 1k curves through eight knots each, re-flattened by chord length every frame — 35 segments a curve | ~246 µs |
| `frame_1k_polygons` | 1k six-point fills, one fragment quad each (ADR 0025) | ~97.5 µs |
| `frame_1k_closed_lines` | the same thousand outlines as closed strokes, six segment quads each | ~97.3 µs |
| `frame_1k_paths_cached` | 1k `path` wedges, their masks in the atlas: one `GlyphMask` quad each and no raster (measured 2026-10-05, with the four rows below, by the alpha.36 pre-tag run, where `frame_1k_polygons` read ~101 µs) | ~212 µs |
| `frame_1k_paths_fresh` | the same thousand on an empty page every time: the raster bound | ~430 µs |
| `frame_1k_paths_rotating` | the same thousand, each turned a little further every frame by `rotate`: one mask each, kept, the angle in the quad | ~224 µs |
| `frame_1k_paths_animating` | the same thousand, every outline moving each frame: a texture of its own each, one raster and one upload a frame | ~449 µs |
| `frame_10k_rects_with_gradient` | `frame_10k_rects` with every cell's solid a `gradient` instead, all the same: one strip in the atlas, ten thousand image quads — about 52 ns a node over a flat box, half of it the boxed group a `hoverBg` pays too (measured 2026-10-05 with the six rows below, in a run where `frame_10k_rects` read ~831 µs; ADR 0042) | ~1.29 ms |
| `frame_1k_rects` | the plain 32×32 grid the two below are read against | ~78.3 µs |
| `frame_1k_turned_rects` | that grid, every cell turned by its own small angle (ADR 0043): its own clip entry, composed and culled by its bounding box — about 56 ns a turned node | ~136 µs |
| `frame_1k_rules` | that grid with three `when` entries on every cell — one over its own width, one on the palette, one on hover (ADR 0069) — through a resize that flips every width entry and a pointer crossing the cells: most of it is the builder reading three closures a cell (`Patch::capture`), about 150 ns an entry (measured 2026-10-26 with the row below, in a run where `frame_1k_rects` read ~98 µs) | ~670 µs |
| `frame_1k_rules_prebuilt` | the same cells built once and cloned per frame, as a replayed instance's journal hands them back: the core's share — resolving the static entries as each opens, the width entry in layout, the match cache — about 45 ns an entry | ~230 µs |
| `frame_1k_shared_gradient` | that grid, every cell the same gradient | ~131 µs |
| `frame_1k_distinct_gradients` | that grid, a gradient of its own in every cell: a thousand strips, every one a hit | ~134 µs |
| `raster_gradient_strip` | a gradient's raster, cold: the 258×3 strip a side takes, three stops | ~4.0 µs |
| `raster_gradient_square` | the 130×130 square a corner or an angle takes | ~24.8 µs |
| `raster_gradient_radial` | the same square, radial | ~41.9 µs |
| `raster_pie_wedge_220px` | one wedge of the `path` example's pie, 220 px across, rasterized cold: what a path costs the first time it is seen | ~8.58 µs |
| `frame_1k_typical_with_8_textures` | `frame_1k_typical` plus eight texture-backed images, registered once and updated once, so each is its own texture and a side-list entry (ADR 0025) | ~128 µs |
| `update_image_1080p_and_frame` | replacing a 1080p frame — the `Vec` handoff, the revision bump, then the frame that draws it; the upload is the backend's (`benches/split.rs` in kui-wgpu under `TEX=1`) | ~136 µs |
| `copy_1080p_frame` | the app's own copy of that 1080p frame, measured beside it so the core's share of `update_image_1080p_and_frame` is the difference | ~139 µs |
| `update_image_1080p_recycled_and_frame` | the same frame copied through `update_image_with` into the buffer the core recycles, as the Node and C doors do: the memcpy and no allocation (backlog W20) | ~116 µs |
| `frame_10k_rects_all_transitioning` | every cell declares a `transition` — nine retained tween slots each | ~1.96 ms |
| `frame_10k_rects_all_declaring_exit` | every cell also declares an `exit`, so the whole frame is kept for the next one to diff against | ~2.46 ms |
| `frame_10k_rects_one_exit` | the same 10k grid with a single cell declaring an `exit` | ~752 µs |
| `drop_1k_rows_plain` | 1k rows removed from the tree in one frame, no exits declared | ~62.2 µs |
| `drop_1k_rows_declaring_exit` | the same removal with exits declared — under the 4096-node budget (512 until backlog DX23), so all 1000 are copied into the store | ~275 µs |
| `drop_5k_rows_declaring_exit` | 5000 rows with exits declared — over the budget, so ADR 0012 refuses it whole: the diff and the count, and no copies | ~817 µs |
| `drop_500_rows_declaring_exit` | 500 rows with exits declared, under the budget, so all 500 are copied into the store | ~136 µs |
| `replay_a_full_depart_store` | replaying a saturated depart store (the 4096-node budget; 512 until backlog DX23) for one frame | ~141 µs |
| `frame_10k_chips_unwrapped` | 10k chips in 100 rows, one line per row | ~658 µs |
| `frame_10k_chips_wrapped` | the same tree with every row breaking onto several lines | ~827 µs |
| `deep_nesting_64_levels` | 16 chains nested 64 levels deep | ~84.6 µs |
| `frame_1k_grow_rows_capped` | a column of 1k grow rows under a staircase of `max_height`s — four passes of the freeze loop with 348 rows frozen, what a pass costs over children the earlier passes settled (RG5) | ~75.2 µs |
| `list_10k_rows_naive` | a 10k-row list held at its middle, built row by row | ~3.83 ms |
| `list_10k_rows_virtual` | the same list through `widgets::uniform_list` | ~18.8 µs |
| `list_100k_rows_virtual` | 100k rows through the same widget | ~18.3 µs |
| `list_10k_rows_variable` | 10k rows of no fixed height through `widgets::list` — two searches and the build; its rows average 32 px against the uniform bench's 24, so fewer are on screen | ~14.7 µs |
| `list_10k_rows_variable_at_one_height` | the variable list told, row by row, that every row is the same height — against `list_10k_rows_virtual`, what the stride buys | ~18.9 µs |
| `list_10k_rows_variable_learning` | a frame that learns a visible row's height — what every frame of a scroll is, and what invalidates the prefix sums | ~14.7 µs |
| `list_10k_rows_variable_learning_far` | the same frame told about a row nowhere near the window, so everything between it and the window is summed again | ~20.1 µs |
| `list_100k_rows_variable` | an order of magnitude more variable rows, where an O(n) rebuild would show | ~14.9 µs |
| `list_100k_rows_variable_learning` | the same 100k list learning a visible row's height | ~14.7 µs |
| `slot_1500_nodes_fresh` | an extension filling a slot with 500 rows — a box, a text and a hover-tracking box each, 1,500 nodes — built fresh every frame (ADR 0045) | ~277 µs |
| `slot_1500_nodes_replayed` | the same frame replayed from what the first fill kept: the gap is the extension's own pushes, which a Rust fill has little of and a Lua or C fill's walk is most of | ~208 µs |
| `edit_value_field` | a focused 40-byte field declared with `EditOptions::value` equal to its text, every frame of ordinary typing (ADR 0047): a compare over the same frame with a seed, which read ~1.25 µs (measured 2026-10-21 with the three rows below) | ~1.25 µs |
| `edit_value_field_splice` | the same field declared a value one character away from its text every frame, so every frame splices, records an undo step and lays the field out again | ~5.12 µs |
| `edit_value_doc` | a focused 100 KB document declared with a value equal to its text: the compare, read line by line in place, over the same frame with a seed, which read ~42.2 µs | ~47.2 µs |
| `edit_value_doc_splice` | the same document declared a value one character away from its text every frame: the copy and the span search, then what a keystroke costs, which read ~195 µs typed into the same document | ~147 µs |
| `walk` (`-p kui-lua --bench walk`) | a settings pane's worth of Lua tables (120 settings: a name, a line of spans, four chips with a background, a radius, a pad and a click payload), built once and lowered every frame, layout and emission included; the diagnostics off, as a release runner has them (on: ~1.75 ms) | ~1.64 ms |
| `build_and_walk` | the same tables built by the view each frame, as a view does: the gap is the script's own time | ~2.50 ms |
| `ffi_rows_1k` (`-p kui-ffi --bench rows`) | a thousand log rows built through the C ABI as a C host builds them: `kui_open_keyed` with a padded, rounded, hover-tracking box and a `kui_msg_int` click message, one `kui_text`, `kui_close`, the whole frame (measured 2026-10-30, with the seven rows below, three interleaved runs; it read ~711 µs before backlog F281) | ~628 µs |
| `ffi_rows_1k_build` | only the build calls of that frame, one frame a sample (the F281 result, before the direct F283 message constructor measured below) | ~271 µs |
| `ffi_rows_1k_finish` | only its `kui_frame_finish`: layout, text emission, hit regions, draw data | ~286 µs |
| `ffi_rows_1k_boxes_only` | the boxes without their text | ~332 µs |
| `ffi_rows_1k_texts_only` | the texts without their boxes, straight under the root | ~281 µs |
| `core_rows_1k` | the same frame through the Rust builder: the gap to `ffi_rows_1k` is what the boundary costs: the message built by value calls, the spec converted, the strings checked | ~552 µs |
| `ffi_components_1k_replayed` | the rows as a thousand components a loaded extension provides, every one replayed, their props built each frame as a C host builds them (`kui_value_map` and four `kui_value_map_set`) — more than building the rows, since a replay pushes the same nodes, clones each kept spec and compares the props (backlog F282) | ~934 µs |
| `ffi_components_1k_replayed_props_kept` | the same with the props built once | ~718 µs |
| `warm_50x200` (`--bench stream`) | fifty 200-column mono lines, the same every frame — a terminal pane at rest | ~85 µs |
| `stream_50x200_log` | the same pane with every line new each frame, thirty-word log vocabulary plus numbers | ~25 ms |
| `stream_50x200_random` | every line new and random printable ASCII, nothing for the shape-run cache to hit | ~64 ms |
| `long_line_100k_first_frame` (`--bench long_line`) | a 100k-character no-wrap line opened in a horizontally scrolling view — shaped in chunks as they show | ~18 ms (was 662 ms whole) |
| `long_line_100k_scroll` | a viewport's width of scrolling through it per frame | ~20.9 µs |
| `long_line_100k_wrapped_first_frame` | the same line as a `wrap: word` paragraph in a vertically scrolling view — rows broken from the chunks' positions | ~33.7 ms |
| `long_line_100k_wrapped_scroll` | a viewport's height of scrolling through it per frame | ~30 µs, up to ~30 ms on a frame that brings a chunk in |
| `long_line_100k_edit` | two characters inserted in the middle, different every frame, the view held there — the chunk they land in reshaped | ~1.26 ms |
| `long_line_100k_rich_first_frame` | the same line as three spans — an editor's caret row — opened at its start | ~17.9 ms |
| `long_line_100k_rich_caret` | the caret span moved one character a frame along it | ~1.23 ms |
| `long_rows_34x500k_steady` | thirty-four rows of 500k characters each, every chunk shaped, nothing changing — what a screenful of a binary costs when it draws none of it | ~2.98 ms |
| `cells_200x50_warm` (`--bench cells`) | a terminal's screen as one `ui.cells` node, unchanged | ~58 µs |
| `cells_200x50_streaming` | the same grid with every character new each frame | ~60 µs |
| `cells_200x50_as_text_nodes` | the same 10k cells as one text node each — the path an app had | ~2.2 ms |
| `halve_4032x3024` (`--bench levels`) | a phone photo's first level (ADR 0044): three million texels, each the linear-light mean of four, opaque (measured 2026-10-09) | ~10.1 ms |
| `first_small_draw` | the frame that first draws that photo on a 400×300 card at 2×: levels 1 to 3 made and level 3 blitted into the page — once per photo per session | ~13.2 ms |
| `warm_small_draw` | every frame after it: the level is on the entry and in the page | ~0.33 µs |

**F283's direct message construction (2026-10-30).** The `rows` bench now
calls the exported `kui_msg_int` and retains the former helper in
`*_inline_message` rows, so both paths run in the same binary. M3 Pro,
one codegen unit (`CARGO_PROFILE_BENCH_CODEGEN_UNITS=1`), three runs with
old/new order reversed on alternate runs, middle medians:

| operation | former inline helper | direct entry point | change |
|---|---:|---:|---:|
| complete 1,000-row frame | 637.4 µs | 597.4 µs | −6.3% |
| 1,000-row build calls only | 278.7 µs | 246.9 µs | −11.4% |

The isolated `message_int_inline` / `message_int_direct` pair includes
freeing the result and batches 10,000 calls per sample to avoid timer
quantization: two runs read 103.1 → 74.6 ns and 105.0 → 78.2 ns
(26–28% less). The allocation test (`cargo test -p kui-ffi --test
messages`) counts seven allocations and two temporary frees for the old
integer constructor, five allocations and no temporary frees for the
direct one. Neither changes replay or layout; the older F281/F282 rows
above are retained as their original measurements, not compared across
sessions to claim another speedup.

**F283's recycled replay handlers (2026-10-30).** Before/after binaries
from `32234fb5` and the replay-event follow-up, one codegen unit, three
interleaved runs with order reversed on alternate runs, middle medians
(M3 Pro):

| operation | before | after | change |
|---|---:|---:|---:|
| 1,000 replayed components, props kept | 731.3 µs | 664.9 µs | −9.1% |
| 1,000 replayed components, props rebuilt | 954.0 µs | 890.4 µs | −6.7% |
| Lua screen replayed | 265.8 µs | 250.7 µs | −5.7% |
| Lua screen memoized | 268.3 µs | 252.6 µs | −5.9% |
| Eight Lua panels all replayed | 272.5 µs | 257.1 µs | −5.7% |
| Eight Lua panels, one changes | 481.0 µs | 475.3 µs | −1.2% |
| Eight Lua panels, all change | 1,839 µs | 1,836 µs | −0.2% |
| Lua screen fresh | 1,610 µs | 1,615 µs | +0.3% |
| Plain C rows | 594.9 µs | 601.9 µs | +1.2% |
| Plain Rust rows | 561.9 µs | 550.6 µs | −2.0% |

The allocation test in `kui-ffi/tests/messages.rs` measures placement
only: the first replay of one unlabelled clickable box allocates five
times for its handler and message; the next three allocate nothing.
Recycling reuses storage, not resolved state, and falls back to cloning
when the previous tree must survive for exits. Other spec groups and
non-box replay doors still clone normally. The journal box gains a spare
event pointer and an optional node index, not another allocation; the
ordinary `NodeSpec` size and clone implementation are unchanged.

`cargo xtask bench-check 32234fb5` passes all nine guarded core rows. The largest
increase in the full suite was `deep_nesting_64_levels` at +6.1%; run
alone it read +1.9% with ±2.1% spread. Other guarded increases were at
most 2.6%. The isolated filter run's script exit is a missing-guards
failure (it expects all nine), not a timing failure; the complete run
passed. These small changes are reported rather than claiming every
non-replay path became faster.

**F284's conservative layout/paint reuse (2026-10-30).** Separate build
outputs were used for before/after binaries (a shared-target trial
produced byte-identical executables and was discarded). Against
`5a794ae9`, with the same new prose benchmark on both sides, one codegen
unit, three interleaved runs, order reversed on alternate runs, middle
medians (M3 Pro):

| operation | before | after | change |
|---|---:|---:|---:|
| Lua screen replayed | 250.8 µs | 204.7 µs | −18.4% |
| Lua screen memoized | 253.4 µs | 207.1 µs | −18.3% |
| Eight Lua panels replayed | 256.8 µs | 210.1 µs | −18.2% |
| Eight panels, one changes | 472.6 µs | 468.6 µs | −0.8% |
| Eight panels, all change | 1,837 µs | 1,838 µs | +0.1% |
| Longer text runs (`lua_prose_replayed`) | 128.3 µs | 92.7 µs | −27.8% |
| Component rows, props kept | 667.1 µs | 598.6 µs | −10.3% |
| Component rows, props rebuilt | 885.7 µs | 811.5 µs | −8.4% |
| Fresh Lua screen | 1,645 µs | 1,640 µs | −0.3% |
| Plain C rows | 590.4 µs | 594.9 µs | +0.8% |
| Plain Rust rows | 552.2 µs | 550.7 µs | −0.3% |

The short-label screen benefits primarily from layout retention; caching
each tiny glyph run proved more expensive than regenerating it. Quad
reuse is restricted to longer plain runs with already prepared glyphs
and no wrapping/clip/decoration side effects. A retained run checks the
complete paint input, including atlas epoch and clip geometry/id.

In this October version the complete supported layout had to match
and a refilled recorded panel took the normal path. See the
[December sibling test](#one-changing-sibling) for the newer exception. Scrollers, floats,
tables, rules, hidden nodes, position animation, exits and non-text
resource nodes are excluded. Snapshots are limited to 4,096 nodes and
quad storage to 32,768 quads. Hits, text placement, selection, events,
diagnostics, focus and accessibility still update every frame.

`screen_phases` reads begin ~8 µs, placement ~100 µs and finish ~95 µs
for replay, against finish ~140 µs fresh. The original F284 projection
of ~100 µs for the entire frame remains a projection, not this result.
Both complete `cargo xtask bench-check 5a794ae9` runs pass all nine core guards.
Deep nesting was the largest increase: +2.5% in the first run, +4.7% on
the final code. Other final guarded rows were within 1%, with a worst
run-to-run spread of 2.4%. These are not claims that every non-replay
path became faster.

**The +4.7% reading did not reproduce** (three further guard runs read
−2.4%, +0.8%, +2.8%; six direct interleaved rounds of that one row read
+0.8%). It was one noisy sample, not a regression. What was real in the
first F284 path was the per-node cost it added inside `emit_node` — the
frame's hottest function, where C41 found +10% from register spills alone
— to test the paint cache: two loads through the nested reuse state and
two branches on every node of every frame, cached or not. The follow-up
restructure (`claude/ui-compare-f284-emit-hot-path`) hoists that to one
byte read once per frame (`Core::paint_cache_on`, set where `emit_frame`
begins), with the bookkeeping — candidate check, text stamp, the cache
lookup — in an `#[inline(never)]` function off the plain path, taking
the fields it needs the way `painter!` splits them rather than `&mut
self`, so a node's `leaf` borrows of the stroke and path stores stay
live beside it. A plain frame's node is back to the branch it always
took. Measured the same way: six interleaved rounds of
`deep_nesting_64_levels` read base 97.0 → head 96.0 µs (−1.1%), a full
guard run reads −1.5% with ±1.5% spread, and the screen gains survive
(replayed 248.6 → 207.9 µs, −16.4%, three interleaved rounds).

What the pairs say. Deriving the access tree costs **~1.10×** the frame it
follows — it was 1.35× before ADR 0016's one built decision, the digest
that skips the derivation when nothing it reads has changed. Shadows under
a faded root are **twice the quads** (20k against 10k)
for **~8%** more frame time, because most of a frame is build and layout
rather than emitting quads. Clipping costs ~11% over the unclipped grid and
rounding that clip costs ~4% more — the radius is nearly free once a node
clips at all (both a few points more than at alpha.10; backlog C29 has the
numbers). A `line` costs ~17% over a plain rect at the same 10k quads —
the line store, the float placement, the endpoint encoding, and since ADR
0023 a layer of its own on the float stack (C29 again; it was ~8%) — and
flattening
is cheaper than the node it hangs off: 1k eight-knot curves cut into ~35k
segments cost ~250 µs, under a third of the 10k-node segment grid, because
per-node work is most of what a frame is and 35 segments ride on one node.
Wrapping every row runs **~1.23×** the same tree laid out one
line per row, and that is the worst case: a row that does not wrap pays
nothing, because the break, the per-line grow and the per-line alignment are
all behind the flag. An exit on one node out of 10k costs ~2% over the plain
grid, so the `any_exit` gate holds — it is declaring exits on *every* node
that triples the frame. And virtualisation is the one difference worth
orders of magnitude: 10k rows cost ~4 ms built row by row and ~18 µs
through the widget, with 100k rows costing the same ~18 µs, because the frame
stops growing with the data. The two `stream` rows are the shaper's, not
the tree's: a pane whose fifty lines are all new every frame costs 25–64 ms
because each line is shaped from scratch, and cosmic-text alone on the same
fifty lines measures the same — a cell grid that never shapes ASCII is
backlog C20. What those frames leave behind is bounded: the shaped-text
cache holds a byte budget (`Core::set_text_cache_budget`, 64 MB by
default) and evicts the least recently drawn entries past it, never what
the last frame drew, so the stream that used to park 3.6 GB of shaped lines
settles at the budget (backlog C16, `tests/text_budget.rs`).

**Allocation traffic while typing.** A caret measured with two calls to
`measure_text` on different prefixes and a row drawn with `rich_text`
produce three distinct layouts. When the row is available, query
`Ui::caret_in_rich_text` at both byte offsets with the same spans, style
and width used for drawing. This shares the layout and keeps ligatures
and bidirectional text in context.

The two typing tests in `crates/kui-core/tests/text_budget.rs` count
requested bytes, including replacement buffers during growth. Each
number is a mean over 32 edits to a growing ASCII identifier on an
M3 Pro with Rust 1.100.1. The stream tests separately check live memory.

| Work per edit | alpha.90 | With scratch buffers | With rolling storage | Test ceiling |
| --- | ---: | ---: | ---: | ---: |
| Measure two prefixes and draw one highlighted row | 343,481 B | 78,305 B | 78,305 B | 100,000 B |
| Query two carets and draw the same highlighted row | 163,969 B | 35,596 B | 4,351 B | 10,000 B |

The baseline uses `bb3bdcd6` built with the same compiler. The middle
column isolates scratch and sizing changes before reusing cached layouts.
The figures cover Kui text work alone. They exclude an application's
document edits, syntax updates and completion indexing.

For a changing row, Kui remembers the keys of the last four distinct
fixed layouts queried for a caret. On a cache miss it can reuse the oldest
one's line, positioned glyphs, paint templates and decoration vectors.
Anything used in this frame or the previous one stays available. The
incoming text must differ by one contiguous change of at most 32 bytes,
bounded by a quarter of the shorter row. This comparison only decides
whether to recycle storage. The full key still determines cache hits.

Undo beyond the four recent versions can require shaping again. Kui
remembers the last 32 recycled keys so revisiting them gets fresh
storage and preserves the redo path. Ordinary cache eviction still
applies. The budget includes a floor for retained vector capacities as
the text shrinks. Growing past a vector's capacity can still allocate.

A single unwrapped, left-to-right paragraph keeps its positioned glyphs
and paint templates at every clipping width. Once laid out, it returns
the intermediate words and glyphs to the font system. Short labels and
longer rows have separate scratch buffers, each capped at 512 KiB.
Right-to-left paragraphs, wrapping, ellipsis and drop caps can change
positions with width and keep their shapes for relayout.

Rich text streams byte ranges from the same string used for accessibility.
Word-cache hits can reuse lookup storage, and decorated rows share paint
scratch space. The secondary word cache keeps short runs and one reusable
slot for runs over 64 UTF-8 bytes. The slot drops buffers above 4,096
glyphs. The layout cache still holds earlier rows for reuse.

Long rich lines hash each chunk directly from the spans that overlap it.
Only chunks selected for shaping need a span vector. In the 160,000-byte
offscreen style change test, that reduced allocation requests from 169
to 12. The test keeps the count below 48 to catch a return to allocating
for every chunk.

**The text rows measure the platform's font as much as the machine.**
`Mono` resolves to a face per platform: SF Mono on macOS, Cascadia Mono
on Windows, DejaVu Sans Mono on Linux (backlog C32). Shaping cost
follows the face, so the `stream` and `long_line` rows do not compare
across operating systems. `long_line_100k_first_frame` reads 18 ms on
the M3 Pro, 2.8 ms on a Ryzen 9 9950X3D under Windows and 0.77 ms on the
same Ryzen under Linux. The 23× spread is mostly the font, not the CPU.
That machine's rows at alpha.15 match HEAD's within 4%, and pinning
Consolas over Cascadia Mono moves them under 2%. Compare those rows
only within one OS. The `cells` rows shape no ASCII and agree
everywhere (55–60 µs).

**On other machines.** The same suite on that Ryzen (2026-09-26, rustc
1.98.1, Windows 11 on the Balanced power plan, and Ubuntu 24.04 under
WSL 2 with rustc 1.96.1): the plain frame rows read 0.88× the table's
medians under Windows and 0.81× under Linux (geometric mean of 27 rows).
Windows costs ~9% on the same CPU. Some rows read 1.3–1.75× slower
under Windows than under Linux: the exit-copying rows, the naive list,
the access tree and `hover_over_10k_regions`. The first three allocate
heavily, and the hover row's reason is not isolated. The 1080p image copy
was 7× slower, because Windows' heap faults in a fresh 8 MB block page
by page where macOS's and glibc's reuse the freed one. That is why a
stream should go through `update_image_with`, which recycles its buffer
(backlog W20). `frame_1k_curves` is the one row the M3 Pro wins on both.

**These numbers went the wrong way once, and this is where that is
recorded.** The four rows this table used to carry were measured on
2026-08-31 (`dabe671`) at ~70 µs, ~510 µs, ~740 µs and ~58 µs. Re-measuring
for the alpha.6 release found them 2.4–2.7× worse — a frame cost that had
grown a little at a time across ~10 feature commits, on benches that declare
none of the features. The cause was `NodeSpec`: it had reached **728 bytes**,
it is moved by value for every node a frame builds, and 31% of a frame was
going into `memmove`.

The cold fields are now behind four boxed groups (events, animation,
accessibility, hover styling), which puts `NodeSpec` at **224 bytes** and
`memmove` back below the profiler's noise floor. That recovered about
two-thirds of the regression — `frame_10k_rects` 1.37 ms → 788 µs — and every
bench in the table moved with it, including ones that touch none of those
fields. A second profile then went after the rest (2026-09-07): the passes
that had grown a per-node read for a feature the frame does not use — the
float, wrap and text walks in layout, the float check in emission, the
hover-style and transition early-outs in the builder — are now behind
tree-level flags or inlined branches, and the open chain carries a spec by
pointer instead of moving it at every call. That took `frame_10k_rects`
from 816 µs to 725 µs and the chips, clip and exit grids 10–14% with it. What
is still above the 2026-08-31 baseline (~1.4×) is measured and is not a pass:
a padded copy of the old struct at 224 bytes reproduces most of it, and the
profile puts it in the app's own builder chain, where a `NodeSpec` is
default-constructed and moved by value before the core sees it. C15 carries
the bisect, both profiles, the padding experiments and both fixes in
[docs/backlog/closed-2026-09.md](backlog/closed-2026-09.md).
`size_of::<NodeSpec>()` now has a
test with a bound on it, so the next inline field has a number to fail against
rather than a release audit to wait for. A fat struct is not the only way to
lose a frame, though, so there is a second guard for the case that test cannot
see: `cargo xtask bench-check` benches HEAD against the previous `v*` tag in a
worktree and fails if one of eight frame benches is more than 10% slower
(`KUI_BENCH=stream` reads another bench file's rows, unjudged). Both sides are
built with one codegen unit, so the comparison is between the two refs' code
and not between two builds' luck (above). It is
run before tagging rather than in CI — the docker runner is too weak to
measure a frame and would false-fail — and it prints the table above with the
run's own medians, so re-measuring these numbers is that same command.

A built-in latency graph shows per-phase frame cost live —
`widgets::latency_hud(ui)` floats it in a viewport corner as a translucent
overlay (`latency_hud_at` picks the corner; `latency_graph` is the inline
form): the last 120 frames as stacked bars (input / view / layout / render /
vsync wait) against the display's frame budget (`env.refresh_hz`, 120 Hz
fallback), with a red cap on frames whose work exceeds it. The runner feeds
`core.stats` and `core.env` automatically; all examples show it.

By default, `Launcher::frame_latency` allows one frame ahead of the
one on screen on Windows and two elsewhere (C47). Windows DX11 can
temporarily allow a second frame under sustained load unless the app
sets an explicit limit of one. On macOS the default is triple
buffering, which gpui also uses, and every vsync gets a frame even when
little is drawn. With one queued frame, a frame whose thread woke a
little late at light load found no free drawable and missed its vsync:
112.5–118.6 fps at 100 and 2,500 boxes on an M3 Pro, against 119.7–120.0
with two. Frames that run back to back (an animation, a drag, a scroll)
start at the display's vsync, from a `CADisplayLink` on the window's view
(macOS 14+), so the extra drawable is slack and not a queue. Measured from
the moment a frame sampled its state to the moment it was on screen, it
takes 17.5–19.2 ms paced, 19.2–19.5 with one queued frame, and 27.5–27.9
with two queued unpaced. A frame drawn from idle, such as a keystroke into
a still editor, is drawn at once. A Node window turns its loop from a
timer and is not paced, so it pays the queued frame: `frameLatency: 1`
trades back. `KUI_FRAME_LATENCY` and `KUI_FRAME_PACING=0` compare without a
rebuild. The Windows wgpu backend queues one frame (RG46). D3D12 waits on its
frame-latency object, and one delivered every vsync of 240 Hz at 100 to
10,000 boxes, so a second would be a vsync of latency for nothing.

**Windows animation pacing (20 December 2026).** On D3D12, a single
animating window driven by the native event loop can wait for the next
swapchain signal just after presenting. Input that arrives during the
wait can reach the next view. The renderer keeps the signal across
resizes without holding a back buffer. It waits at acquisition as usual
for idle frames, pumped or multi-window runners, and queues longer than
one frame. It also keeps the usual overlap when any of the last eight
frames spent at least two thirds of the refresh interval on work.
`KUI_FRAME_PACING=0` leaves the wait to wgpu.

On Windows 11, Ryzen 9 9950X3D and RTX 5080 at 240 Hz, three alternating
release pairs against `c51ebc1f` used a 1500 × 1008 physical client.
During a continuous 40-row log scroll, median time from posting a key
to seeing its acknowledgement in DXGI desktop duplication fell from
10.73 to 6.17 ms. The p95 fell from 12.40 to 8.09 ms. These are medians
of the three runs and exclude physical keyboard and display delay. Each
scene ran for 2.6 seconds with 300 ms discarded. With 40,000 animated
boxes the desktop update rate held at 240/s rounded, with a p99 interval
of 4.75 ms. Choosing smaller initial wgpu heaps for windowed D3D12
devices reduced quiet-window private commit from 340 to 163 MiB.
Working set held at 102 MiB. The interactive Windows regression test is
`cargo test -p kui-native --test windows_pacing`.

**Windows startup and idle memory.** The standalone runner starts the
D3D12 device while the event thread prepares the font catalog and runs
app setup. It still creates the window and swapchain on the event thread.
If the device cannot present to that window, the runner retries adapter
selection with the surface. A pumped runner opens the device with the
surface from the start.

On its private D3D12 device the runner requests 262,144 live non-sampler
bindings. wgpu otherwise allocates a million descriptors up front. A
cached texture binding uses two, shared across draws. The runner issues
only direct draws, so it can also skip wgpu's indirect-validation
pipelines. Validation builds and explicit `WGPU_VALIDATION_INDIRECT_CALL`
settings keep their requested behavior. Host and windowless devices
keep their ordinary limits and validation.

On the desktop above, which also has an AMD integrated GPU, six more
alternating release launches per build measured process creation to
the first frame marker in DXGI desktop duplication. With warm caches
and an otherwise quiet client, the median fell from 533 to 497 ms
relative to the pacing change above. Private commit fell from 160 to
136 MiB and working set from 99 to 98 MiB, sampled before any input.
With 40 text rows, one extra draw during startup moved the working set
by almost 3 MiB. After six key acknowledgements and a second idle,
four launches per build measured 165 to 140 MiB of private commit and
105.5 to 104.5 MiB resident. The larger remaining startup cost is
adapter discovery. wgpu 30.0.2
creates a device on every eligible D3D12 adapter to query capabilities,
even when the first adapter is usable.

**Default Windows D3D11 renderer (21 December 2026).** Windows now
starts with [DX11](../crates/kui-dx11/README.md) and can recover on
wgpu. Set `KUI_NATIVE_DX11=0` to start on wgpu. The first comparison,
before the scrolling cache change below, ran DX11, wgpu D3D12 and
GPUI 0.3.0 on the RTX 5080 at 240 Hz. Each fresh
release process used a 1500 × 1008 client and warm caches. Launch and
quiet memory figures are medians of six alternating launches per build.
Memory covers the process working set and private commit, excluding VRAM.

| Renderer | First desktop frame | Quiet working set | Private commit | 40k tiles, updates/s | Scroll key p50 | Scroll key p95 |
|---|---:|---:|---:|---:|---:|---:|
| Kui D3D11 | 223 ms | 53.6 MiB | 59.1 MiB | 239.94 | 3.60 ms | 5.76 ms |
| Kui wgpu D3D12 | 498 ms | 98.3 MiB | 135.4 MiB | 240.00 | 6.38 ms | 8.27 ms |
| GPUI | 319 ms | 52.7 MiB | 67.9 MiB | 6.28 | 5.91 ms | 7.86 ms |

Each framework rebuilt its own tree of 40,000 individual tiles. The
D3D11 grid had a 5.05 ms p99 interval and 10.37 ms median input latency.
wgpu measured 4.87 and 9.68 ms respectively. At lower loads, the D3D11
runner samples input later in each refresh. In three six-second runs
scrolling 40 visible log rows, the desktop showed 239.40 updates/s
with a 4.46 ms p99 interval on D3D11. wgpu and GPUI each showed
239.99 updates/s with p99s of 4.47 and 4.72 ms. The table gives
medians of run statistics. All 168 posted keys per renderer were seen
in DXGI desktop duplication. These timings exclude hardware input
and panel scanout.

With 64 animated opacity groups containing text and custom fragments
plus eight backdrop blurs, D3D11 sustained 238.91 updates/s at 3.52 ms
median key latency, against 238.73 and 6.53 ms for wgpu. Across three
fresh processes per case, the first blur took 2.54 ms from key callback
to desktop and a child window reached its first view in 28.83 ms.
The previous backend opened wgpu for these operations and took about
483 and 455 ms. A first custom fragment with blur and opacity took
14.63 ms, including shader compilation. Simulating device loss still
cost about 436 ms to switch all windows to wgpu.

In the [GPU parity test](../crates/kui-native/tests/windows_dx11.rs)
the two Kui renderers produced identical RGBA values for 11,136,000
pixels across 18 frames at 100%, 150% and 200% scale on this machine.
The test permits a single level of channel rounding on other drivers.

**Scrolling memory.** With only 40 virtual log rows visible, the core
kept hundreds of shaped layouts. Each row moved through many display
slots, so the changing-label heuristic left it in the general cache.
It stayed below the 64 MiB budget and waited for the 240-frame sweep
to discard entries unused for over 300 frames. A counting allocator
showed a median 478 cached layouts and 20.2 MiB of live Rust allocations
after warm-up. A separate 3 MiB cache experiment confirmed that keeping
fewer old layouts removed most of the extra working set.

The [text cache](../crates/kui-core/src/text.rs) now tracks short
single-line labels that change slots at least twice across consecutive
uses. It checks those rows every eight frames, retaining at least eight
frames of history for a reversal. A row revisited after a gap while
still cached returns to ordinary retention. Trimming the shaper's word
cache as the rows retire bounds the memory held by old words. A second
allocator run measured a median 52 layouts and 3.56 MiB live. The
general budget stays at 64 MiB. The [regression tests](../crates/kui-core/tests/text_budget.rs)
cover reversal, revisits and a header shifting stationary text.

Three rotating-order six-second trials posted Windows wheel messages
during animation. Each notch advanced the same virtual log by three
extra lines, bypassing toolkit-specific scroll physics. All 1,007
measured inputs had a matching marker in desktop duplication. The
D3D11 build with the prior cache was included in each rotation.

| Renderer | Wheel p50 | Wheel p95 | Updates/s | p99 interval | Working set | Private commit |
|---|---:|---:|---:|---:|---:|---:|
| Kui D3D11 | 3.48 ms | 5.77 ms | 239.21 | 4.53 ms | 61.66 MiB | 65.50 MiB |
| Kui D3D11, prior cache | 3.47 ms | 5.81 ms | 239.37 | 4.58 ms | 80.85 MiB | 85.31 MiB |
| GPUI | 6.11 ms | 7.90 ms | 239.99 | 4.54 ms | 58.78 MiB | 76.52 MiB |
| Kui wgpu D3D12 | 6.24 ms | 7.96 ms | 240.00 | 4.54 ms | 106.23 MiB | 142.39 MiB |
| egui 0.38.1 | 18.52 ms | 20.42 ms | 239.65 | 4.67 ms | 209.72 MiB | 425.02 MiB |
| Iced 0.14.0 | 26.16 ms | 27.99 ms | 239.99 | 4.54 ms | 189.24 MiB | 236.31 MiB |

Both D3D11 builds had 0.07% of observed intervals over 6.25 ms. The new
default reached the desktop in 225 ms with a 53.60 MiB working set and
59.06 MiB of private commit across four quiet launches.

In four alternating ten-second trials per D3D11 build, median wheel
latency went from 3.55 to 3.53 ms and the p99 frame interval from 4.47
to 4.49 ms. One new-build trial had 42 intervals longer than 6.25 ms,
including a 27 ms wait. CPU maintenance took under 0.08 ms around
those gaps. The other three trials had one or two late intervals each.
Two follow-up trials per build also had one or two late intervals each.
Pooling all six trials per build, wheel p50 went from 3.66 to 3.49 ms,
p95 from 5.71 to 5.64 ms and p99 frame interval from 4.89 to 4.66 ms.
The new build recorded 49 late intervals out of 13,887, compared with
7 out of 13,931 before.

Of those 42 long desktop intervals, 21 skipped a frame marker. Desktop
duplication reported two accumulated frames in each case. In 20 of the
21, both application frame intervals stayed within 6.25 ms. Of the 21
gaps between consecutive markers, 16 had a wait over 6.25 ms on an
adjacent frame. The original run lacked per-present timestamps, so
individual gaps cannot all be attributed.

In a three-minute follow-up with benchmark logs buffered outside the
app, one of 43,121 desktop intervals exceeded 6.25 ms. All 1,752 wheel
inputs were observed. Wheel p50/p95 was 3.39/5.36 ms, p99 frame interval
4.41 ms and median working set 62.41 MiB. At the gap, `Present` took
0.03 ms and the DXGI frame-latency wait took 21.58 ms. A minimal Win32
D3D11 app also had a long wait about three seconds after its first
frame, even with capture off. In a separate gap the capture missed a
marker that DXGI frame statistics recorded. Disabling the runner's
pacing sleep left the long wait in place and raised wheel p50 from
3.35 to 6.37 ms in 75-second trials.

**Windows swapchain follow-up.** The trials above used an opaque HWND
chain. GPUI 0.3.0 used three flip-sequential buffers, premultiplied
DirectComposition, `Present(0)` and a separate `DwmFlush` thread. In
two short scrolls GPUI had no late intervals. Disabling DirectComposition
in GPUI produced a 7.89 or 8.10 ms gap about 0.88 s into each scroll.

Changing just Kui's buffer count, flip mode or sync interval left the
stall in place. With a DirectComposition visual, changing only the
swapchain alpha mode from ignored to premultiplied cut the maximum
slot waits from 14.14 and 21.57 ms to 3.75 and 3.99 ms. This comparison
isolates a working configuration on this machine. It cannot identify
what the driver or compositor did during a wait.

Kui now prefers premultiplied composition for opaque windows too. It
keeps two buffers, one waitable frame slot and normally uses `Present(1)`. Composition
alone added about 0.27 ms from view start to desktop. Sampling input
up to 0.3 ms later under light load recovered that time. The updated
75-second trace had no intervals over 6.25 ms in 17,926 measured
intervals. Its longest frame-slot wait was 3.84 ms. All 728 wheel
inputs were observed, with p50/p95 of 3.30/5.31 ms, a 4.46 ms p99
frame interval and a 62.43 MiB median working set.

Two 12-second trials and one 60-second trial per release build used
the same buffered desktop observer without the extra DXGI probes.
The old build showed the early delay in all three runs. The updated
build had one later gap of about 8.5 ms in each short run and none
in the longer run. Both 60-second runs observed all 582 wheel inputs.

| 60-second scroll | Wheel p50 / p95 | p99 interval | Longest gap | Working set | Private commit |
|---|---:|---:|---:|---:|---:|
| HWND | 3.41 / 5.59 ms | 4.39 ms | 12.84 ms | 62.06 MiB | 66.01 MiB |
| Premultiplied composition | 3.37 / 5.36 ms | 4.46 ms | 4.77 ms | 62.27 MiB | 65.84 MiB |

Over four alternating warm launches per build, median time to the
first desktop marker was 227.04 and 227.05 ms respectively. Idle
working sets were 53.82 and 53.90 MiB.

**Adaptive DX11 pacing on a hybrid desktop.** Rendering on the Ryzen
9950X3D's Radeon iGPU while the RTX 5080 drove the display exposed a
different problem. During light scrolling at 240 Hz the slot wait and
input delay repeatedly spanned two refreshes. The old runner built and
delivered 120 fps. Using `Present(0)` without a display clock delivered
240 fps but built about 358 fps.

After three consecutive waits over 1.5 refresh periods, the runner
waits for vertical blank on the output containing the window. Input
and layout can then run before the swapchain slot is acquired. Only
the frame paced by that display tick uses `Present(0)`. The usual
single-window and light-work checks still apply. See the
[DX11 scheduling rules](../crates/kui-dx11/README.md#selection-and-pacing).

In a 60-second release run, Kui built 239.99 fps and Desktop Duplication
observed 239.91 fps. Wheel post to desktop marker p50/p95 was
6.80/8.61 ms, p99 interval 4.56 ms, working set 91.53 MiB and private
commit 117.96 MiB. The last initial late marker arrived 61 ms into
the run. After excluding the first 300 ms there were five late
intervals out of 14,321 and all 580 wheel events reached a marker.
These results measure a cross-adapter desktop. They don't establish
latency on a monitor wired directly to the integrated GPU.

**Dense text and heavy DX11 builds.** On the same hybrid desktop a
frame changing 1,280 three-digit labels spent 3.35 ms publishing to
an active Windows accessibility client. The runner had already stopped
its timer. Indexing children by parent eliminates a full tree scan per
node. Publication now counts as maintenance, and the display tick can
precede that work while input is still pending. The adapter receives
every changed label.

Building 40,000 colored tiles instead exposed two other costs. Waiting
for one slot could serialize the next build with the cross-adapter copy.
On the 9950X3D, slow builds also correlated with UI thread migrations
between caches. See the [scheduling rules](../crates/kui-dx11/README.md#selection-and-pacing)
for when the runner allows a second outstanding present and when it
requests a frame-scoped CPU set preference.

The table compares the previous adaptive DX11 build with the updated
one. Two release passes ran in opposite order at 240 Hz, with a
1500 × 1008 window, 3.25 seconds per scene and the first 300 ms excluded.
Latency measures a posted wheel message to the first matching desktop
marker. The tile and label scenes acknowledge input while animating.

| GPU | Scene | Desktop fps | Median latency, ms | p99 interval, ms |
| --- | --- | ---: | ---: | ---: |
| Radeon | 40k tiles | 120.0 → 240.0 | 20.45 → 10.44 | 8.84 → 4.52 |
| RTX 5080 | 40k tiles | 208.9 → 239.3 | 11.61 → 6.51 | 8.88 → 4.57 |
| Radeon | 1,280 labels | 180.4 → 240.0 | 8.57 → 8.71 | 9.36 → 4.59 |
| RTX 5080 | 1,280 labels | 120.0 → 240.0 | 7.34 → 4.31 | 8.75 → 4.60 |

On the RTX, four of 1,408 desktop intervals exceeded 6.25 ms for
40k tiles, with no late app view starts. On the Radeon, the lighter
1,000-tile scene still delivered only 233.6 fps for 240 built.
Working set changed by at most 1.1 MiB across the paired suite.
Private commit increased by 2.9 MiB on the Radeon 40k scene.
With three fresh launches per build running only that scene, the
Radeon went from 120.0 to 239.8 fps. Median working set went from
104.8 to 104.9 MiB and private commit from 158.7 to 159.2 MiB.

Editing latency (`cargo bench -p kui-core --bench editing`, divan since
the alpha.60 pre-tag pass, so `KUI_BENCH=editing cargo xtask bench-check`
reads it): a keystroke into a focused multiline editor — the edit, then
the full frame it causes, warm caches. Measured 2026-10-22 on a loaded M3
Pro (an earlier hand-read of the old bench, on the same machine idle, put
the 100k keystroke at 1.4 ms + 2.1 ms), one codegen unit; the medians
repeated within 8% across runs:

| bench | what | median |
|---|---|---|
| `keystroke_500_lines` | one character typed into 500 lines, and the frame it causes | ~230 µs |
| `keystroke_10k_lines` | the same into 10k lines | ~390 µs |
| `keystroke_100k_lines` | the same into 100k lines | ~7.3 ms |
| `keystroke_100k_lines_on_change` | the 100k keystroke into an editor that declares `on_change`, whose `change: {text}` carries the whole text every keystroke (ADR 0047, decision 7) | ~17 ms |
| `keystroke_apply_100k_lines` | the 100k edit alone, the frame run untimed between samples: the half RG156 tripled, when the text was copied for an editor that declared no `on_change` | ~3.1 ms |
| `cosmic_insert_and_shape_500_lines` | cosmic-text alone, an insert and its reshape in 500 lines, for scale | ~170 µs |

Current runs of the direct shaper row use the unpublished
`kui-cosmic-text-tests` harness in `crates/kui-cosmic-text-tests`. It compiles
the same embedded source as kui-core.

The rows time the whole keystroke because one short call timed alone
reads bimodal on this machine (the 500-line edit alone 86 to 266 µs),
wider than the guard's 10%; the apply row is the exception, kept for
the regression it caught, and read against `keystroke_100k_lines`. The
frame half's quad count is flat at every size because glyph emission is
viewport-culled (a huge document emits only the visible screenful), and
single-line reshapes go through cosmic-text's shape-run cache. This bench
never regressed with the frame benches above — at `dabe671` it measured
0.084/0.045 ms at 50 lines and 0.134/0.116 ms at 10k — because its frame
is 1860 quads, not 10k nodes, which was itself a clue that the cost was
per node.

Layout solver, atlas packer, key scheme, event dispatch, editing,
measurement, layout events, diagnostics and the Lua binding are covered by
tests (`cargo test --workspace`; `cargo xtask test` runs the same binaries
side by side, `--node` adds Node's); `npm test` in `packages/kui` covers the
Node encoder and the corpus scenes. The smoke round
(`cargo xtask smoke`) opens eight windows at a time. [CHANGELOG.md](../CHANGELOG.md)
lists per release what was added and, separately, what an app can delete.

**Frame allocation tests.** Run the declaration and frame checks with
the message derive enabled.

```sh
cargo test -p kui-core --features derive --test access_allocations \
  --test declaration_allocations --test frame_allocations \
  --test message_allocations --test shortcut_allocations
```

These tests count allocation requests on the test thread, including
zeroed allocations and resizes. They warm the view before checking
reuse. Compare a handler with its scalar equivalent to isolate the
cost of copying a map. Test changed data as well as steady frames so
an unchanged output cannot hide stale values.

Builders can run before they know their node or window. They reuse
storage from discarded declarations on the same thread. Each property
group can reclaim up to 1,024 boxes during the next build and keeps
at most 256 unused boxes at its end. Up to 1,024 short access names can
match by exact content during that build. Unused names expire when the
build finishes. See [Replay allocations](replay-allocations.md) for the
1,000-row measurements and memory tradeoffs.

Messages keep up to 64 maps per field count for zero to three
fields. Menus keep at most 192 empty strings of at most 256 bytes.
Interleaved windows may miss reuse. Live handlers, journal entries and
menu labels own their data. Large inputs still work and can allocate
normally.

## One changing sibling

On 2026-12-28, the [screens benchmark](../crates/kui-ffi/benches/screens.rs)
drew a changing ticker above an unchanged 1,100 × 2,200 panel containing
96 long text runs. The ticker changes every frame. It either remains
32 px high or alternates between 32 and 56 px. The benchmark checks
that only the second component replays and reads the core's layout
and emit spans. Emit includes traversal and hit regions as well as
quad generation. These are CPU times, with no GPU presentation.

| Panel | Baseline layout | Retained layout | Baseline emit | Retained emit |
| --- | ---: | ---: | ---: | ---: |
| Stationary | 5 µs | 3 µs | 35 µs | 29 µs |
| Moving | 5 µs | 3 µs | 35 µs | 35 µs |

Apple M3 Pro on AC, macOS 27.2.1, Rust 1.100.1. The baseline was the
development checkout after batch 6 on `57a82bd3` with the new benchmark.
The comparison used the same fixture during batch 7. Five runs per
binary alternated which ran first. Project builds paused for the
comparison. Each cell is the median of the run medians, in whole
microseconds, after 32 warm-up frames followed by 200 recorded frames.

```sh
CARGO_PROFILE_BENCH_DEBUG=0 cargo bench --locked -p kui-ffi --bench screens -- sibling_phases
```

For mixed frames the core considers one large replayed panel with a
fixed width and height at the root. It keeps the largest eligible
candidate of at least 16 nodes, checks its final range, keys, parents,
declarations, shaped text and font and viewport context, and skips
the four sizing passes for those nodes. It still positions the tree.
A change of origin disables paint retention until the panel is
stationary. Copying the quad runs on every move made emission slower
in a preliminary run. The [reference tests](../crates/kui-core/src/runtime/layout_reuse.rs)
compare positions, quads, clips, access trees and clicks with fresh
layout and exercise viewport, font and atlas invalidation. In addition
to the exclusions above, wrapping rows, baseline alignment and calculated
clamps use the normal passes in mixed frames.
