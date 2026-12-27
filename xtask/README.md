# Workspace tasks

Run `cargo xtask --help` anywhere in this workspace. Cargo builds the private
`xtask` package from the lockfile. Task paths are relative to the repository
root. Use `mise install --locked` for the pinned tools and `mise exec -- cargo
xtask …` when mise is not active in your shell.

| Goal | Command |
| --- | --- |
| Test the runner itself | `cargo test -p xtask` |
| Run selected Rust tests without rebuilding native plugins | `cargo xtask test -p kui-core,kui-lua --no-artifacts scroll` |
| Run the C build, Rust suites, doctests and Node tests | `cargo xtask test --bindings --node` |
| Run CI checks | `cargo xtask check` or `cargo xtask check fmt clippy` |
| Check generated files | `cargo xtask gen --check` |
| Regenerate after a schema change | `cargo xtask gen` |
| Check the book roster alone | `cargo xtask book-examples --check` |
| Exercise the C and Odin examples | `cargo xtask cbuild --run` and `cargo xtask odin test` |
| List headless smoke tests | `cargo xtask smoke --headless --list` |
| Build the book and live examples | `cargo xtask book-build --install-tools` |
| Check the web optimizer and bindgen | `cargo xtask web-build-test` |
| Install the pinned nightly and list targets | `cargo xtask toolchain fuzz` and `cargo xtask fuzz list` |
| Compare frame benchmarks | `cargo xtask bench-check HEAD~1` |
| Check release versions | `cargo xtask check-version` |
| Build a release binary | `cargo xtask build-release runner win32-x64` |
| Package the corresponding runner | `cargo xtask pack-runner win32-x64` |
| Deploy an example to a booted simulator | `cargo xtask mobile ios` or `cargo xtask mobile android` |

`test` runs binaries concurrently, schedules slow ones first using
`target/test-times.json` and writes individual logs under `target/test-logs/`.
Use `-j 4` to cap concurrency, `--no-doc` to omit doctests and `-- --ignored`
to forward libtest flags. A failing suite exits with 1. A build failure exits
with 2. `--bindings` wires the pinned wgpu-native and Odin installations for
this invocation. The three `mise run` shortcuts delegate to the same commands.

`gen` covers Lua, add-ons, Node, rustdoc, key tables, Odin and the book.
Add-on generation needs Lua 5.4 or newer. Odin generation uses clang.
Use `--skip odin,node` to omit named steps or `--only node` to check just the addon with `--check`. `check core` and `check web`
need `rustup target add wasm32-unknown-unknown`. The live book and web
runner use `WASI_SDK_PATH` as described in [book setup](../docs/book/src/setup.md).

For release preparation, packaging and publishing, follow
[the release guide](../docs/releasing.md). `release-prep` runs the formatter
and generators in write mode on a clean tree. A version argument also
updates manifests, documentation and lockfiles after the checks pass.

## Adding a task

Register a command in [main.rs](src/main.rs) and keep the work in a module.
Use [common.rs](src/common.rs) for subprocesses, filesystem operations,
Cargo metadata and artifacts. [platform.rs](src/platform.rs) owns target
triples, release filenames, archives and checksums. Call another module
directly when composing tasks. The example binaries stay in `kui-devtools`
so running a lightweight task doesn't compile the UI or its backends.
