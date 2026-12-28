# kui-ffi-{version}-{platform}

kui's library for C and Odin on {platform}: `libkui_ffi`, with default features, so `kui_run` (the windowed runner) is in, shared and static.
`BUILD.txt` names the target, the toolchain and, on Linux, the glibc it
needs (2.28 or newer). Linux builds of the runner also link Fontconfig
and FreeType for Wayland window titles. Install both runtime libraries
for the shared build and their development packages for static linking.
`include/` holds the C headers: `kui.h`, and,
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

The library without the runner - no kui_run, wgpu, winit or audio
device, shared only, for a host that brings its own window - is
`kui-ffi-core-{version}-<platform>`, a quarter of this archive's size.

## C

```sh
export PKG_CONFIG_PATH=$PWD/lib/{platform}/pkgconfig
cc -std=c11 app.c $(pkg-config --cflags --libs kui) -o app          # shared, with its rpath
cc -std=c11 app.c $(pkg-config --cflags --libs kui-static) -o app   # static
# by hand: the dynamic library, found at run time through the rpath
cc -std=c11 -I include app.c -L lib/{platform}/shared -lkui_ffi -Wl,-rpath,'$ORIGIN/lib/{platform}/shared' -o app
# static: link.txt's last line is what the archive needs besides itself
cc -std=c11 -I include app.c -L lib/{platform}/static -lkui_ffi $(tail -1 lib/{platform}/static/link.txt) -o app
```

On macOS the rpath is `@executable_path/...` rather than `$ORIGIN/...`.
With MSVC: `cl /std:c11 /I include app.c /link /LIBPATH:lib\win32-x64\shared kui_ffi.dll.lib`, with `kui_ffi.dll` beside the program; for the static one `kui_ffi.lib`, link.txt's last line and `/NODEFAULTLIB:libcmt` from `lib\win32-x64\static`.

## Odin

Point a collection at this directory and import the package - `import kui
"kui:kui"` with `-collection:kui=<this directory>` - or copy `kui/` and
`lib/` into your project side by side: the package links from `../../lib`
beside it, so the two travel together. `kui/c/kui_c.odin` links libkui_ffi from `lib/{platform}/` itself, as
vendor:raylib links its own, the static library by default, so the
program needs nothing beside it:

```sh
odin build app -collection:kui=<this directory>
# the shared library instead, found at run time through an rpath (on
# Windows, copy lib/win32-x64/shared/kui_ffi.dll beside the program)
odin build app -collection:kui=<this directory> -define:KUI_SHARED=true \
  -extra-linker-flags:"-Wl,-rpath,<absolute>/lib/{platform}/shared"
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
