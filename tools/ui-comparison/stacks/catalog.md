# Native font allocation census

The [headless example](../kui/examples/catalog.rs) counts requests to the Rust
allocator from just before native session creation until a sample taken
20 ms after it returns. Asynchronous preparations can still be active at this point.
It then enumerates families and reloads the installed fonts. The [runner](catalog.py)
rejects a change in family count across launches or any changed face during reload.
This includes other Rust objects created with the session. File mappings, native
framework allocations, allocator rounding and page residency are separate.

For an isolated comparison, use the baseline tree described in the desktop
benchmark README. Apply only the changes in `kui-core/src/{text,session}.rs`
and `kui-native/src/system/fonts.rs` and its submodules to a second copy.
Both copies need the same `catalog.rs` under the probe's `examples`. From
`tools/ui-comparison` use the paths to the two probe directories.

```sh
for app in "$old" "$candidate"; do
  cargo build --release --locked --manifest-path "$app/Cargo.toml" --example catalog
done
python3 stacks/catalog.py "$old/target/release/examples/catalog" \
  "$candidate/target/release/examples/catalog" >local-catalog.csv
```

The previous scan copied a file path into every published face. The native
loader already holds the path once per source. It reuses that source only
when path, file revision and validated face indices still agree. The new
catalog identifies a face by the retained source and its index. A path map
is built for the duration of each scan. Between scans the loader retains a
slice of source references. Names, localized aliases, PostScript metadata
and the ordering used by fallback selection are unchanged.

## Results

On the M3 Pro, [ten alternating launch pairs](catalog.csv) reported the same
counts on every launch of each build. Both listed 689 families and found zero
changed faces on reload. An independent display-list check matched at every
checkpoint for all five headless workloads.

| Rust session allocation metric | Previous Kui | With font changes | Reduction |
| --- | ---: | ---: | ---: |
| Live blocks | 7,725 | 6,390 | 1,335 |
| Live blocks up to 64 bytes | 6,048 | 4,794 | 1,254 |
| Live requested bytes | 673,502 | 586,696 | 86,806 |
| Allocation requests | 29,800 | 28,466 | 1,334 |

The 1,335 paths accounted for 68,014 requested bytes in the first iteration.
Keeping the slice between scans saved another 18,792 bytes. The final version
copies the family list and PostScript name explicitly, so their allocations
can move from `FaceInfo::clone` to a caller in an optimized call tree.
