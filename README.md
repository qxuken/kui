# kui

kui is a UI library for Rust. You describe what is on screen as a tree of
boxes and text; kui lays it out, draws it, and hands back what the user did
as plain data. Underneath is a clay-style flat-array layout solver, on top
an iced-style `view` / `on_event` loop, and text shaping is part of the
core. Because a frame is data all the way down, Lua, C and Node bind to
the same contract the Rust builders use.

Kit also supports native [presentations as code](addons/kit/PRESENTATIONS.md)
in Lua/Teal and TSX: interactive content, reveals, private presenter views
and PNG export. Theme presets accept the project's fonts, colors and sizes.
Try `kui run addons/kit/samples/presentations -- --presenter`.

## Crates

| crate | role | |
|---|---|---|
| `kui-native` | The crate most apps use: a window (winit), the GPU renderer, the built-in controls and the `App` trait | [crates.io](https://crates.io/crates/kui-native) · [docs.rs](https://docs.rs/kui-native) |
| `kui-core` | The bindable contract: the flat per-frame tree, the flex solver, the text stack (cosmic-text + a glyph atlas), events as data, resources, the quad display list | [crates.io](https://crates.io/crates/kui-core) · [docs.rs](https://docs.rs/kui-core) |
| `kui-metal` | Single-pass Metal encoder for Apple GPUs on macOS | [Source](crates/kui-metal) |
| `kui-dx11` | Default Direct3D 11 renderer on Windows, with wgpu fallback | [Source](crates/kui-dx11) |
| `kui-wgpu` | The wgpu backend batches compatible quads into instanced draws. Fragments, textures and sprite buffers can split a batch. | [crates.io](https://crates.io/crates/kui-wgpu) · [docs.rs](https://docs.rs/kui-wgpu) |
| `kui-value` | Plain data on no kui core: `Value`, its JSON reader, the message conversions, Lua conversions behind `lua`; re-exported by `kui-core` | [crates.io](https://crates.io/crates/kui-value) · [docs.rs](https://docs.rs/kui-value) |
| `kui-channel` | The data channel: named, typed columns one handle names, read from any thread, filtered, sorted and laid on lanes in Rust; re-exported by `kui-core` | [crates.io](https://crates.io/crates/kui-channel) · [docs.rs](https://docs.rs/kui-channel) |
| `kui-trace` | The recording format: its reader and writer, the `kui-trace` tool (`dump`, `stats`, `convert`, `diff`, `synth`) and, behind `lua`, a recording as channels | [crates.io](https://crates.io/crates/kui-trace) · [docs.rs](https://docs.rs/kui-trace) |
| `kui-derive` | `#[derive(Message)]`: an enum that travels through the frame as data and comes back typed | [crates.io](https://crates.io/crates/kui-derive) · [docs.rs](https://docs.rs/kui-derive) |
| `kui-lua` | Lua extensions via mlua: scripts return table trees and receive events as tables | [crates.io](https://crates.io/crates/kui-lua) · [docs.rs](https://docs.rs/kui-lua) |
| `kui-kit` | Kit's typed component builders and embedded `extension()` loader: no runtime Lua assets to distribute | [Kit](addons/kit/README.md) · [Rust counter](addons/kit/examples/kit_counter.rs) |
| `kui-ffi` | The C API (a cdylib, a staticlib on request, plus [include/kui.h](crates/kui-ffi/include/kui.h)): flat builder calls, opaque `KuiValue` payloads, `repr(C)` draw data, a windowed runner via callbacks, and `CExtension`, a C shared library as a guest in another host's frame | [crates.io](https://crates.io/crates/kui-ffi) · [docs.rs](https://docs.rs/kui-ffi) |
| `kui-node` | The Node.js addon (napi-rs) behind the [`@qxuken/kui`](packages/kui) npm package: JSX views lowered into the IR in one call per frame, Elm-style messages as data. Ships through npm, not crates.io | [packages/kui](packages/kui/README.md) |

## Install

```bash
cargo add kui-native
```

which writes the one line a project needs:

```toml
[dependencies]
kui-native = "0.1.0-alpha.95"
```

Every release so far is an alpha. A requirement like `"0.1.0-alpha.34"`
is a floor that admits every later alpha; `Cargo.lock` keeps the version
you tested, and `"=0.1.0-alpha.34"` pins it in the manifest.

macOS and Windows need nothing beyond a Rust toolchain.
On Linux, install `pkg-config` and the development packages for ALSA,
Hunspell, Fontconfig and FreeType. On Debian and Ubuntu these are
`libasound2-dev`, `libhunspell-dev`, `libfontconfig-dev` and `libfreetype-dev`.

Linux apps using the default accessibility features from crates.io
should also apply the [AccessKit patch](third_party/accesskit/README.md#using-kui-from-cratesio)
in their workspace root to use zbus 6.12 or later.

A window also loads `libxkbcommon` (plus
`libxkbcommon-x11` on X11), the X11 client libraries (`libX11`,
`libXcursor`, `libXrandr`, `libXi`) or `libwayland-client`, and
`libvulkan` with a driver or `libEGL`. A missing one fails when the window
opens, with the library's name in the error. File dialogs go through the
XDG desktop portal; without one on the session bus, every dialog answers
as if cancelled.

The first build takes a few minutes: it compiles a GPU renderer.

From C or Odin there is nothing to build: each release on
[GitHub](https://github.com/qxuken/kui/releases) carries, for each of
linux-x64, linux-arm64, darwin-arm64 and win32-x64,
`kui-ffi-<version>-<platform>.tar.gz`, that platform's `libkui_ffi` with
the windowed runner, shared and static, and
`kui-ffi-core-<version>-<platform>.tar.gz`, the library without it for a
host that brings its own window, shared only (`.zip` for win32-x64).
Each carries kui.h, the Odin package and a README.md with the link lines.

## Hello, window

The whole of kui in one program. An app is a type with a `view` that
declares the frame from scratch, and a launcher opens a window around it.

```rust
use kui_native::{App, TextStyle, Ui};

/// The app is any type. It holds the state; this one has none yet.
struct Hello;

impl App for Hello {
    /// Called once per frame. Everything on screen is declared here,
    /// from scratch, every time.
    fn view(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.text("Hello, kui", TextStyle::new(24.0).color(theme.fg));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    kui_native::app("Hello").size(360.0, 200.0).run(Hello)
}
```

Put that in `src/main.rs` and `cargo run`. From a checkout of this
repository it is `cargo run -p kui-native --example tutorial_01_hello`.

This window starts the [Rust tutorial](examples/README.md#tutorial)
in [the kui book](https://kui-book.qxuken.dev). Learn layout, input,
motion and responsive views, [draw an interactive chart](docs/book/src/canvas.md),
test without a window and load extensions. Later chapters show how to
build a Lua app and a presentation.

## Developing

Run `cargo xtask --help` from the checkout for the task list. The
[private xtask crate](xtask/README.md) drives local development and CI.
For a quick Rust-only run, try `cargo xtask test -p kui-core --no-artifacts`.

The checkout pins Node in `.node-version`, Rust in `rust-toolchain.toml`
and the fuzz nightly in `fuzz/rust-toolchain.toml`. mise reads those files;
the remaining build and release tools are in `mise.toml`, with downloads
and checksums for the four supported platforms in `mise.lock`.

```sh
mise install --locked
cargo xtask gen --check
cargo xtask test --bindings --node
```

Use `mise exec -- <command>` without shell activation. The C compiler,
platform SDK and system libraries still come from the machine; see
[releasing](docs/releasing.md) for the native verification prerequisites.
To change a tool, update its version file and run
`mise lock --platform linux-x64,linux-arm64,macos-arm64,windows-x64`.
CI uses the same files in locked mode.

## Documentation

- **[The kui book](https://kui-book.qxuken.dev)** includes live examples,
  a Lua playground and [chapter sources](docs/book/src/SUMMARY.md).
- **[Kit samples](addons/kit/samples/README.md)** include an HTTP client,
  a dashboard, a SQLite notebook, a settings window and a presentation.
- **API reference on docs.rs**:
  [kui-native](https://docs.rs/kui-native),
  [kui-core](https://docs.rs/kui-core),
  [kui-wgpu](https://docs.rs/kui-wgpu),
  [kui-derive](https://docs.rs/kui-derive),
  [kui-lua](https://docs.rs/kui-lua),
  [kui-ffi](https://docs.rs/kui-ffi).
- **[How do I…](docs/howto.md)** answers common questions and points to
  the reference or an example. Search it with `kui docs`.
- **[Mobile and packaging guides](docs/book/src/SUMMARY.md#how-to-guides)**
  cover running the Tasks pack on iOS and Android and signing a macOS app
  from Linux Docker.
- **[docs/props.md](docs/props.md)**: every prop, element, event,
  warning, theme role and metric, with its JSX, Lua, C and Odin spelling in
  the same row. Generated from the schema, so it cannot drift.
- **[examples/README.md](examples/README.md)**: the map of every example
  in Rust, C, Lua, Node and Odin, what each shows and how to run it.
- **[docs/guide.md](docs/guide.md)**: testing without a window, the
  devtools panel, the same app from Node, Lua and C, and the reference
  documents in detail.
- [Kui networking design](docs/kui-networking.md) explores native interaction,
  composable data and reconnects on the prototype branch.
- **[docs/design.md](docs/design.md)**: the design notes (one schema for
  every binding, events, focus, modals, transitions, text, windows,
  audio, the C ABI) and the layout solver pass by pass.
- **[docs/performance.md](docs/performance.md)**: the benchmark table and
  what it says, editing latency, frame pacing.
- **[docs/releasing.md](docs/releasing.md)**: the registries, how a
  release is cut, CI, the smoke rounds and the audits.
- **[docs/status.md](docs/status.md)**: what v0 does not do, by area.
- **[docs/adr](docs/adr)**: design records, the decisions that are hard
  to reverse and would look arbitrary without their context.
- **[CHANGELOG.md](CHANGELOG.md)**: per release, what was added and,
  separately, what an app can delete.
- **[packages/kui](packages/kui/README.md)**: the Node package,
  `@qxuken/kui`: JSX views, an Elm-style `update`, a headless `createApp`
  and the same devtools.

## License

MIT, see [LICENSE](LICENSE).
