# kui-ffi-core-{version}-{platform}

kui's library for C and Odin on {platform}: `libkui_ffi`, built without the runner: no `kui_run`, no wgpu, no winit, no audio device, for a host that brings its own window and draws `kui_draw_data` itself (`include/kui_wgpu.h` draws it on a WebGPU device of its own). Shared only: it is the library to link beside another Rust library (below), and a quarter of the full archive's size.
`BUILD.txt` names the target, the toolchain and, on Linux, the glibc it
needs (2.28 or newer). `include/` holds the C headers: `kui.h`, and,
header-only, `kui_glfw.h` and `kui_sdl3.h` (GLFW's or SDL3's keys and
pointer) and `kui_wgpu.h` (kui's frame on a WebGPU device of your own).
`kui/` is the Odin package, with `kui/glfw`, `kui/sdl3` and `kui/wgpu`
the same three.

For SDL3 composition, set `SDL_HINT_IME_IMPLEMENTED_UI` to `"composition"`
before `SDL_Init`, then start text input for the window. Pass each SDL event to
`kui_sdl3_event`, including key presses and focus changes. After each frame call
`kui_sdl3_set_text_input_area(&input, window)` on the main thread so
the system can position candidates at the caret. The Odin equivalents
are `on_event` and `set_text_input_area` in `kui/sdl3`.

The full library - the runner in, shared and static - is
`kui-ffi-{version}-<platform>`.

## C

```sh
export PKG_CONFIG_PATH=$PWD/lib/{platform}/pkgconfig
cc -std=c11 app.c $(pkg-config --cflags --libs kui-core) -o app   # with its rpath
# by hand
cc -std=c11 -I include app.c -L lib/{platform}/shared -lkui_ffi -Wl,-rpath,'$ORIGIN/lib/{platform}/shared' -o app
```

On macOS the rpath is `@executable_path/...` rather than `$ORIGIN/...`.
With MSVC: `cl /std:c11 /I include app.c /link /LIBPATH:lib\win32-x64\shared kui_ffi.dll.lib`, with `kui_ffi.dll` beside the program.

## Odin

Point a collection at this directory and import the package - `import kui
"kui:kui"` with `-collection:kui=<this directory>` - or copy `kui/` and
`lib/` into your project side by side: the package links from `../../lib`
beside it, so the two travel together. `kui/c/kui_c.odin` links the shared library from `lib/{platform}/shared/`,
which the program finds at run time:

```sh
odin build app -collection:kui=<this directory> \
  -extra-linker-flags:"-Wl,-rpath,<absolute>/lib/{platform}/shared"
# on Windows, copy lib/win32-x64/shared/kui_ffi.dll beside the program
```

`-define:KUI_LIB=<name>` links a library of your own instead. The
package's own documentation is packages/odin/README.md in the repository.

## Beside another Rust library

Every Rust static library carries its own copy of Rust's standard
library, and the full one also carries wgpu and winit for `kui_run`.
Linked into one program with another (wgpu-native's `libwgpu_native.a`,
say), the linker stops at the symbols both define: `rust_eh_personality`,
and on macOS `RawWindowMetalLayer`'s classes. Link the shared library
instead; each keeps its copies to itself.

kui.h's `KUI_ABI_VERSION` is what this library answers from
`kui_abi_version()`; a program built against another header refuses it.
