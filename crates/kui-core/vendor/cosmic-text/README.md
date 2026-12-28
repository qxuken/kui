# Embedded cosmic-text

Kui's text shaper is derived from cosmic-text 0.19.0. The upstream source
and font fixtures retain their original MIT, Apache-2.0 and font licenses.
[Upstream cosmic-text](https://github.com/pop-os/cosmic-text)

The published upstream base is 0.19.0, from commit
`c24886c2471e5606587c46090cd25dbbf209186b`.
[Upstream base commit](https://github.com/pop-os/cosmic-text/commit/c24886c2471e5606587c46090cd25dbbf209186b)

The local change defers variable-weight eligibility checks until fallback
selection reaches a candidate. Matching and candidate ordering use the
same metadata and rules. This lets the native font worker prepare the
files a text actually needs while keeping the complete font inventory.
Monospace fallback yields its preferred face before preparing the
remaining candidates and resumes their existing order if shaping needs them.
After an initial miss on one character, the exhaustive fallback search
can skip a face whose Unicode character map excludes it. Preferred
families and the order of remaining candidates stay unchanged. Decomposable
characters, mirrored characters, whitespace, the nonbreaking hyphen and
longer runs retain full shaping. A host can check a deferred file's
character map without loading the entire face.
Additional edits satisfy the workspace's lint checks.

The font system shares the host’s validated database through an `Arc`.
The first session edit or mapping of an unprepared file takes a private
copy, preserving face IDs while keeping other sessions unchanged. Reading
shared or in-memory fonts keeps the database shared. A fresh shape run
reserves its measured glyph count so each single space occupies one glyph
slot. Appending further runs to a word still grows its buffer geometrically.
Fresh nonempty lines reserve one span before either the ASCII or general
bidirectional path. Extra direction changes grow the vector as needed.

The workspace uses HarfRust 0.12 and Skrifa 0.44 so shaping, metrics, and
Swash 0.2.10's rasterizer share read-fonts 0.41. The shaping call uses
`ShapeOptions` with the existing cached plan and the run's font features;
the local matching, fallback, variation coordinates, and cache policies are
unchanged. The recorded upstream source base remains 0.19.0, with this
dependency/API adaptation applied locally. Keep these dependency generations
aligned when updating them and run the private harness's rendering tests
against the existing image references.

The shape-run cache also includes the run's direction. This fixes FZ14
and FZ18, where neutral text shaped right to left could be reused in a
left-to-right paragraph, including another window sharing the session.

For uniformly styled words of up to 15 UTF-8 bytes, the run cache groups
entries by their full default attributes. Each word keeps its bytes, byte
length and writing direction inline in a 16-byte key. Words with attribute
spans and longer words use the original key. Both maps age together.

For nonempty lines consisting entirely of printable ASCII (0x20–0x7e),
the automatic paragraph direction and all embedding levels resolve to
left-to-right at level zero. `src/shape.rs` builds that single span directly,
skipping Unicode property lookup, level arrays and tab adjustment. Controls,
tabs and non-ASCII text still take the full bidi path. Both paths use the
same word breaks, font selection, shaping and layout. A plain ASCII word
without attribute spans skips the compatibility scan, and cache keys clone
the defaults stored in `src/attrs.rs` directly.

For a plain recycled label, `BufferLine::try_update_label` in
`src/buffer_line.rs` can keep unchanged words of an existing printable
ASCII shape. The edit must fit inside one word and preserve byte length,
line-break classes, punctuation and shaping attributes. The shaper rebuilds
the entire changed word, including any ligatures and font fallback. Layout
and painting are recomputed. Other edits follow the ordinary full-line path.

The source is a private module of kui-core and ships inside its package.
The unpublished `kui-cosmic-text-tests` workspace package in
`crates/kui-cosmic-text-tests` compiles the same source for upstream tests and
direct shaper benchmarks. Its fonts and test images stay in that test
package.

Module integration qualifies upstream `crate::` paths through
`crate::cosmic_text::` and fixes the former feature predicates to kui's
configuration. `std`, `swash`, and `shape-run-cache` are enabled. Other
upstream feature predicates are disabled. These mechanical adaptations
apply to imported updates along with the functional fixes.
Desktop discovery constructors live in the private test harness. The
embedded runtime receives font metadata and byte sources from the host.
Standalone upstream doctest examples remain as reference text. The
private harness runs the upstream integration and rendering tests.

The embedded module inherits kui-core's compilation profile. The private
harness is optimized separately in development. Use Core for application
measurements and the bench profile for comparisons with the direct shaper
benchmark.

Updating this copy requires an explicit vendor refresh. Compare a new
published upstream release with the recorded base, merge its changes into
this directory, and resolve the local differences. The font-loading
patches are in `src/font/system.rs` and `src/font/fallback/mod.rs`.
The direction fix is in `src/shape_run_cache.rs` and `src/shape.rs`.
Regression coverage is in the private harness's `font_match_laziness`
tests and kui-core's `tests/shaped_direction.rs`. Preserve the private
module paths, workspace dependencies, licenses, and modification notices.
Update the base version and commit recorded here after the refresh.

Validate a refresh with upstream's shaping and rendering tests, the kui
workspace tests, native startup measurements, and portable-core checks.
Review the new release's dependencies and license notices as part of the
update. When upstream supplies equivalent lazy matching and fallback
behavior, remove the corresponding local patches. Once it covers both
changes and the direction key, the implementation can return to an
upstream cosmic-text dependency.
