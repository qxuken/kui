# Font catalog startup allocations

These pilots isolate the two catalog changes from the other work on the app
menu, renderer and presentation. The final desktop comparison uses the
combined build. No launch in this directory contributes to the quiet suite.

## Ownership and lifetime

The face database already stores faces in a slot map. It owns each family's
name, aliases and PostScript name as strings. A separate arena would duplicate
that storage unless the database itself changed its ownership model. Likewise,
a second slot map would require translating IDs during every rescan.

Instead, sessions use the original database slots until a distinct catalog
arrives. They capture their original IDs just before the first replacement.
Even a rescan reporting no changes can assign different slots. Capturing
before that comparison protects both installed faces and app-added fonts.

The system scanner also borrows the first face index from the database for
the duration of the scan. It allocates a list only on seeing a second distinct
index in a file. This applies to installing fonts and to loading a directory.
The retained file source still owns its validated indices. Neither change
adds a step to text measurement, shaping, layout or rendering.

## Measurements

Across [ten paired launches](census.csv) of the [Rust allocator census](../../stacks/catalog.md),
requests fell from 28,095 to 27,509 and live requested bytes fell from 584,193
to 565,753. The deferred ID table accounts for one fewer retained allocation
and 18,440 fewer bytes. Both builds retained 4,719 blocks of at most 64 bytes.
Both saw 686 families and no changes at reload. Use the family count from
the same paired run because installed fonts can change.

A [four-way headless comparison](zones.csv) used the same instrumented
executable for all variants. Each run created a fresh native session and
waited 20 ms, before opening a window or doing a reload. The collector
sampled process RSS and the default malloc zone. Eight rotations put each
configuration in every position twice. Values are medians in KiB.

| Policy | Process RSS | Default zone live | Default zone fragmentation |
| --- | ---: | ---: | ---: |
| Previous | 11,696 | 762 | 1,486 |
| Defer ID table | 11,608 | 742 | 1,434 |
| Borrow index | 11,680 | 762 | 1,446 |
| Both | 11,624 | 742 | 1,426 |

A [three-pair desktop check](desktop.csv) of uninstrumented probes in
the idle scene gave a different result. With both changes the default
zone held 23 KiB less live memory, yet fragmentation rose by 125 KiB and
RSS rose by 144 KiB. AppKit, renderer and allocator activity all affect
those snapshots. The allocation savings are repeatable. These pilots alone
do not establish a desktop RSS improvement.

## Reproduction

Use the previous comparison source and the same probe files in a disposable
copy. For the candidate, copy the changes to `crates/kui-core/src/session.rs`,
`crates/kui-core/src/runtime/resources_api.rs` and the borrowed file indices
in `crates/kui-native/src/system/fonts.rs`. Keep warmups unchanged across the
pair. Build and run the [census](../../stacks/catalog.md) before applying
the instrumentation. Use [idle.py](../idle.py)'s `sample` on the two
uninstrumented release executables three times each in alternating order.

For the four-way experiment run the following from the disposable
candidate's repository root with the diagnostic files copied over.
The patch adds environment switches, a readiness message and a short
pause to the catalog example. It is only for the diagnostic.

```sh
dir=tools/ui-comparison
git apply "$dir/rss/catalog/inspect.patch"
cargo build --release --locked --manifest-path "$dir/kui/Cargo.toml" --example catalog
python3 "$dir/rss/catalog/zones.py" "$dir/kui/target/release/examples/catalog" >local-zones.csv
```
