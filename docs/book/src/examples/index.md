# Examples

The gallery collects the Rust programs with a top-level `.rs` file in
`apps/`, `widgets/`, `features/` or `tools/`. Open a page for its source
and run command. For programs with their own project layout, see the
[wgpu host](https://github.com/qxuken/kui/tree/main/examples/rust/apps/host_pass)
and the [native mobile app](https://github.com/qxuken/kui/tree/main/examples/rust/apps/mobile).

Most windowed examples use the repository's private `kui-devtools`
harness. To try the same view and `on_event` in your project, launch
them with `kui_native::app` as in [Hello, window](../hello.md).

Live examples compile the Rust source shown below them to WebAssembly.
Use Reload example to start a fresh instance. The command-line
tools below write text and have no canvas. The browser hands the
example file names instead of desktop paths, and downloads recordings
as MP4 or WebM. Fragment, line and backdrop blur need WebGPU.

- [`apps/`](apps.md): How it composes: an app owning its state, keymap or pane tree, touching whatever it needs.
- [`widgets/`](widgets.md): One element or one built-in control, in every state it has.
- [`features/`](features.md): One cross-cutting behaviour, with exactly the widgets it touches.
- [`tools/`](tools.md): Registered as an example for want of a better slot, and not one: a corpus dump.
