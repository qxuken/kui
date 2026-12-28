# kui for Odin

kui's C API from Odin, in two packages, nearly all of it generated.

| | |
| --- | --- |
| `kui/` | **package kui**, the binding an app imports: `generated.odin` (from kui.h and the prop schema) and the hand-written files beside it |
| `kui/c/` | **package kui_c**, kui.h mirrored: every declaration, prefix dropped (`kui_open` → `c.open`, `KuiSpec` → `c.Spec`, `KUI_GROW` → `c.GROW`) |
| `gen/` | the generator, in Odin |

```odin
import kui "kui:kui"                    // -collection:kui=<this repo>/packages/odin

State :: struct { count: int }
Inc   :: struct {}                       // {kind = "inc"}, as #[derive(Message)] spells it
Dec   :: struct {}
Msg   :: union { Inc, Dec }

view :: proc(s: ^State, ui: ^kui.Ui) {
	t := kui.theme(ui)
	kui.root(ui, {width = kui.GROW, height = kui.GROW, main_align = .Center, cross_align = .Center, bg = t.bg})
	if kui.column(ui, {gap = 12, pad = kui.pad(24), bg = t.surface, radius = 12}) {
		kui.text(ui, fmt.tprint(s.count), {size = 48})
		if kui.row(ui, {gap = 8}) {
			kui.button(ui, "-1", Dec{})
			kui.button(ui, "+1", Inc{})
		}
	}                                        // closed here, by @(deferred_in)
}

on_event :: proc(s: ^State, ev: kui.Event) {
	switch _ in kui.message(ev, Msg) {
	case Inc: s.count += 1
	case Dec: s.count -= 1
	}
}

main :: proc() {
	state: State
	kui.run("Counter", &state, view, on_event)
}
```

The whole counter, with its context menu and the `--headless` self-check
every binding's counter runs, is
[`examples/odin/apps/counter.odin`](../../examples/odin/apps/counter.odin).

## Running it

```sh
cargo xtask odin run counter              # builds libkui_ffi, opens the window
cargo xtask odin test                     # every example's --headless self-check
cargo xtask odin check                    # regenerate, then vet everything
cargo xtask odin gen                      # regenerate from kui.h and the schema
cargo xtask odin gen --check              # fail if a rerun would change anything
cargo xtask odin slots                    # the extension contract across Odin, C and Rust
```

## Containers, and a layout that looks wrong

A container is always `if kui.box(ui, spec) { ... }` (and `column`, `row`,
`radio_group`, `fragment_open`): it closes at the end of the `if`'s block
through `@(deferred_in)`. Two spellings compile and go wrong:

- a bare `kui.box(ui, {bg = ...})` stays open to the end of the enclosing
  block, and every sibling after it lands inside it. The openers are
  `@(require_results)`, so this one no longer compiles; a box with no
  children is `kui.rect(ui, spec)`, opened and closed in one call.
- `if !kui.column(ui, spec) do return` closes the column at once, since
  the `if` is its block, so its children land in the parent. An opener is
  always true: there is nothing to return from.

When the layout looks wrong, `kui.set_diagnostics(ui, true)` and
`kui.take_warnings(ui)` say what the core noticed: `unclosed-node` for a
view that returned with a node open, `layout-of-without-handler` for a
`layout_of` on a node that declares no `on_layout` (it keeps no rect for
those). `kui.find` reads the access tree, which holds the nodes assistive
technology is told about, by name; every node's rect is in
`kui.set_inspect(ui, true)` and then `kui.nodes(ui)` after a frame: each
with its key, parent, depth, kind, label and rect.

`odin` comes from PATH, or set `ODIN` (and `ODIN_ROOT` to its directory
if your environment points it at another Odin). The binding is checked
with the CI pin `dev-2026-11a`. On macOS and Linux, run
`mise exec -- cargo xtask bindings-setup` before `cargo xtask odin test`
to include the GPU host example. This puts the pinned wgpu-native
library where the mise installation of Odin expects it.

The examples link `kui_ffi` as a system library with `-L` and an rpath into
`target/<profile>`; on Windows with `/LIBPATH` and `kui_ffi.dll.lib`, and
cargo xtask odin copies `kui_ffi.dll` into `target/odin` beside them, since Windows
has no rpath. Outside this repository, pass your own
`-extra-linker-flags`, or `-define:KUI_LIB=<name>`.

## Linking a prebuilt library

Outside this repository there is no cargo build to link. Each release on
GitHub carries, for linux-x64, linux-arm64, darwin-arm64 and win32-x64,
`kui-ffi-<version>-<platform>.tar.gz` (the library with the runner,
shared and static) and `kui-ffi-core-<version>-<platform>.tar.gz` (the
library without it, shared only), `.zip` for win32-x64: this package as
`kui/` beside kui.h, with that platform's `libkui_ffi` under
`lib/<platform>/`, and a `kui/c/kui_c.odin` that links it itself from
`../../lib`, the way `vendor:raylib` links its own - so keep `kui/` and
`lib/` side by side (backlog F278; until alpha.72 the Odin archive was
its own, with a second copy of the libraries inside the package). Each
archive's `kui_c.odin` names its own platform: a project that vendors
the package for several targets unpacks their archives into one
directory and keeps one `kui_c.odin` per target, or links by
`KUI_LIB`. Importing the package is all a program does:

```sh
odin build app -collection:kui=$ODIN_PACK          # import kui "kui:kui": static, nothing beside the program
odin build app -collection:kui=$ODIN_PACK -define:KUI_SHARED=true \
  -extra-linker-flags:"-Wl,-rpath,$ODIN_PACK/lib/linux-x64/shared"   # the shared library, found at run time
```

The `kui-ffi-core` archive's `kui_c.odin` links its shared library
whatever is asked: it carries no other.

The static build is the default and takes the system libraries its
`link.txt` lists (ALSA's `asound` on Linux, the frameworks on macOS); on a
platform the pack does not carry, `KUI_LIB` applies as it does here.

**Linking another Rust static library? Use the shared one.** Every Rust
archive carries its own standard library, and kui's carries wgpu and
winit for `run` as well, so a program that also links wgpu-native's
`libwgpu_native.a` (`vendor:wgpu`) stops at the linker with
`duplicate symbol '_rust_eh_personality'` and, on macOS,
`RawWindowMetalLayer`'s classes. `-define:KUI_SHARED=true` with the rpath
above keeps each library's copies to itself. The library without the
runner (the `kui-ffi-core` archive, or `cargo xtask pack-ffi
--no-runner`) drops wgpu and winit for a host with its own window, but
not the standard library.

The Linux and macOS packs are checked as packed, by `cargo xtask pack-ffi
verify` on each release's runners: the counter built against each kind,
the static one with no flags at all, and run `--headless`. The Windows
pack is built there and not yet run. To build the library yourself
instead, `cargo xtask pack-ffi` writes one platform's pack,
`target/pack/kui-ffi-<version>-<platform>/`, with `include/kui.h`, the
dynamic and static library together in `lib/`, and `link.txt`:

```sh
# dynamic: libkui_ffi beside the program, found by rpath
odin build app -extra-linker-flags:"-L$PACK/lib -Wl,-rpath,$PACK/lib"
# static: a directory with only libkui_ffi.a in it, and what link.txt says
odin build app -extra-linker-flags:"-L$STATIC_DIR $(tail -1 $PACK/link.txt)"
```

On Windows the two are told apart by name, so `lib/` serves both:

```sh
# dynamic: kui_ffi.dll.lib, the default; copy kui_ffi.dll beside the program
odin build app -extra-linker-flags:"/LIBPATH:$PACK\lib"
# static: kui_ffi.lib, link.txt's line, and Rust's CRT (the DLL one) for both
odin build app -define:KUI_LIB=system:kui_ffi.lib -extra-linker-flags:"/LIBPATH:$PACK\lib <link.txt's last line> /NODEFAULTLIB:libcmt"
```

link.txt names `windows.0.53.0.lib` and `windows.0.52.0.lib`,
windows-targets' import libraries, which no SDK has; the pack carries them
in `lib/`. Odin links the static CRT and the archive was built for the
DLL one; `/NODEFAULTLIB:libcmt` keeps one CRT in the program, as Odin's own
vendor packages do for such a library (without it, LNK4098 warns of two).

The static program carries kui and needs nothing beside it (on Windows,
the VC++ runtime any MSVC Rust program needs). The counter is 35 MB on
macOS, 62 MB on Linux and 14 MB on Windows, dead-stripped from archives of
75 MB, 156 MB and 113 MB. Both ways run the counter's `--headless` drive
green on macOS arm64, Linux arm64 (in a bare Debian container), Linux x64
and Windows x64.

## File jobs

Keep one `files := kui.files_new(wake)` per run. It clones the runner's
waker. Use `kui.files_new()` for a custom loop that polls on its own.

```odin
request := struct {op, path: string}{"read", "notes.txt"}
id, err := kui.files_start(files, request)
if id == 0 {
    // Inspect code and message before freeing the rejected request's error.
    kui.value_free(err)
}
```

On each wake, drain `id, result, data := kui.files_poll(files)` until
`id == 0`. Check `kui.as_bool(kui.get(result, "ok"))` and release the
map with `kui.value_free`. A read or list returns an owned channel.
The slice from `kui.channel_get_bytes(data)` is read-only and lives until
`kui.channel_free(data)`. For a write, pass `kui.channel_bytes(bytes)`
as the third argument to `files_start` and free that channel after submission.

Use `kui.files_cancel(files, id)` to prevent an uncommitted change.
At exit, `kui.files_shutdown(files)` drains up to five seconds before
requesting cancellation. Poll final replies before `kui.files_free(files)`
if their outcomes matter. See [the binding](kui/files.odin) and
[the headless checks](../../examples/odin/tools/surface.odin).

## Extensions

An Odin program can load plugins, and an Odin plugin loads into any host:
Rust, C, Node, Lua or Odin. A host loads one with `ctx_add_extension`
on a context of its own and places what it provides with `component`
(ADR 0067). A plugin is a shared library exporting the `kui_ext_*`
symbols of kui.h's contract, each a line over `extension.odin`'s helpers:

```odin
@(export) kui_ext_abi      :: proc "c" () -> u32 { return kui.ABI_VERSION }
@(export) kui_ext_view     :: proc "c" (user: rawptr, ui: ^kui.Ui) { kui.ext_view(user, ui, view) }
@(export) kui_ext_on_event :: proc "c" (user: rawptr, ev: ^kui.Ext_Event) { kui.ext_on_event(user, ev, on_event) }
// ...and name, components, init, free: examples/odin/features/slots/panel.odin
```

`view` and `on_event` have `run`'s shapes. `instance_name` says which
component is being drawn and `instance_params` what the host placed it
with; `emit(ev, prop, fields)` raises one of its events, which the host
hears as the message it passed in that prop. Build with
`-build-mode:shared -define:KUI_PLUGIN=true`, plus
`-extra-linker-flags:"-Wl,-undefined,dynamic_lookup"` on macOS. The plugin
then links no kui at all, and every `kui_*` resolves from whichever host
loads it, as `panel.c` does.

`cargo xtask odin slots` runs the contract across languages, each pair's
`--headless` drive: the panel placed and replayed, a click on it routed
to it and not the host, and its `on_toggle` back as the host's own
message, about the panel's instance. The pairs are the Odin host
with the Odin and C panels, and the C and Rust hosts with the Odin panel.

## Where each part comes from

```
crates/kui-ffi/include/kui.h ──clang -ast-dump=json──┐
                                                       ├─ gen ─┬─ kui/c/kui_c.odin     the header, mirrored
kui_core::schema ──cargo run --example schema-dump──┘         ├─ layout.c ─ clang ─ kui/c/layout.odin
                                                               └─ kui/generated.odin   the typed layer
packages/odin/kui/*.odin (hand-written) ─ read by gen ─────────┘
```

**From the prop schema** (`kui_core::schema`, the table every binding is
generated from or checked against):

- `Spec` and `Text_Style`: one field per `PROPS` row and `CUSTOM`
  composite, documented by the row's own doc, with the procedures that
  lower them to `KuiSpec` / `KuiTextStyle`. A row that names a
  `KuiSpec` field lands on it by kind. The rest are in
  [`gen/policy.odin`](gen/policy.odin)'s `LOWERING`. A `KuiSpec` field
  no row writes stops the generator.
- The core's events: `events.odin` is hand-written, but the generator
  checks every `EVENTS` kind that carries data has its `X_Event` struct
  with every payload field the schema names, and, where the data rides in
  a field of the app's message (ADR 0047), its `With_X` struct holding
  just that field, which an app's message embeds with `using _:`.
- The verbs: every `DOORS` row with a C cell reaches Odin, documented
  with the row's doc and its Rust name.

**From kui.h**, read by clang:

- An enum or bit set per family of constants (`ENUMS` in the policy),
  member values taken from C and checked against the schema's name lists.
- A *door* for every C function: a proc named as in C without `kui_`,
  whose signature is lowered from the C one. Out-params come back as
  results (`#optional_ok` when it is a value and whether there was one).
  Pointer-and-count pairs are slices. Arrays the call fills come back as
  temp-allocated slices. Codes are enums, ids are distinct handles
  (`Image`, `Font`, `Sound`, `Fragment`, `Playback`), and a `KuiValue`
  is any Odin value. A struct parameter kui.h lets be NULL is a `Maybe`
  (`theme_set(ui)` goes back to deriving). A node opener closes at the
  end of the `if` it is called in.
- A mirror per C struct a door takes or returns. It has no `size` header,
  slices instead of pointer and count, enums and `bool`s instead of
  `uint32_t`, `Maybe` where the INIT macro is not the zero value
  (`Play.volume`), and `_to_c` / `_from_c` procedures. A struct that needs
  none of that is an alias of the C one.

**By hand**, where a nicer shape than the C one matters: the elements
(`view.odin`: `root`, `box` / `row` / `column` with
`@(deferred_in)` closing, `text`, the stock widgets taking their state,
`devtools_tab_open`, which closes only what it opened),
messages (`message.odin`), the run loop with typed state (`run.odin`),
the types with helpers and the twins that cross by a cast
(`types.odin`), the plugin side (`extension.odin`), and the one door whose
shape the header says only in prose (`doors.odin`).

The split is mechanical: **a C function a hand-written file calls is
hand-written; every other one gets a generated door**, unless `SKIP` gives
the reason it needs none (two, both "the hand-written door covers it").
So the binding covers kui.h whole by construction: 272 functions, 219
doors generated, 51 hand-written, 2 skipped at ABI 25. A function added to
the header is a door on the next `gen`, or an error naming it.

And at runtime:
[`examples/odin/tools/surface.odin`](../../examples/odin/tools/surface.odin)
is `examples/c/tools/surface.c` through package `kui`, plus a last section
for what the C binding leaves to its other programs (the drawing
elements, tokens, announcements, a dismissed popup, the OS appearance, the
extension doors' refusals). Between it and the counter, every generated
door and every hand-written one is called, and what comes back is
checked: `cargo xtask odin test`.

## Why it cannot drift silently

- `kui/c/layout.odin` is printed by a C program the generator writes:
  the C compiler's size, alignment and offset for every struct field and
  its value for every constant (848 `#assert`s at ABI 25). `kui/c` does
  not compile against a header it no longer matches.
- The hand-written twins that cross by a cast (`Size`, `Span`, `Cell`,
  `Quad`, `Keyframe`, `Enter`, `Run_Config`, the `Key_Mods` bit_field) are
  pinned field by field, or bit by bit, to `kui/c`.
- Every policy row is checked when it is used. A row that matches
  nothing (a renamed field, a removed function, a typo) stops the
  generator as stale.
- `gen --check` fails when the checked-in output is not what a rerun
  writes, the way `cargo xtask book-examples --check` does.
- The scene corpus holds what the doors *do*:
  [`tools/conformance.odin`](../../examples/odin/tools/conformance.odin)
  rebuilds every scene of `kui_core::conformance` through `Spec` and the
  doors. Its report must equal the reference byte for byte, as the Rust,
  Lua, C and Node adapters' do. All 57 scenes match. Its first run found
  the polygon and polyline doors passing a float count where kui.h counts
  points, so the core read past their arrays. They take `[][2]f32` now
  (`POINTS` in the policy).
- `run` and `new_ui` refuse a library whose `kui_abi_version()` is not
  the generated `ABI_VERSION`.

## Not here yet

- A Windows leg in CI. By hand, `gen --check`, `check`, `test` and `slots`
  run green on Windows x64 and Linux x64 as on macOS arm64. So does
  `KuiStr` as Odin's `string`, passed by value under each one's C ABI
  (71 parameters, through surface and the scene corpus): 16 bytes by
  reference on Windows x64, in two registers on SysV and arm64. Windows
  gen prints the same 848 layout asserts.
- An ADR and a book page.

## CI

`check` in `.github/workflows/ci.yml` installs the Odin release pinned as
`ODIN_VERSION`, plus clang, after the C round. It then runs `gen --check`,
`check`, `test` and `slots`, the last reusing the C panel, the C host and
the Rust host the round before it built.
