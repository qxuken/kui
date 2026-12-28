# kui-access

kui's access tree to the platform's accessibility API (NSAccessibility, UI Automation, AT-SPI) through [AccessKit](https://accesskit.dev).

The core (`kui-core`) derives the access tree, announcements and the requests assistive technology sends back as plain data. This crate hands them to the platform:

- the translation every bridge shares: the tree as an AccessKit `TreeUpdate`, a platform request as the core's `AccessRequest`, and the `Feed` that decides when a window's tree is sent;
- `HostBridge` (feature `platform`, on by default): AccessKit's platform adapter on a window a host made itself — an `NSView` or `NSWindow` on macOS, an `HWND` on Windows, AT-SPI on Linux — with no winit.

The runner (`kui-native`) uses the translation for its own windows. A Rust host with its own window attaches a `HostBridge`; a C host calls `kui_access_attach` from `kui.h`.

On Linux and the BSDs, AT-SPI needs the host to report keyboard focus and the client area in physical screen pixels through `HostBridge::window_state` after attaching and whenever either changes. Use a zero origin on Wayland. Register a thread-safe event poster with `HostBridge::set_waker` so a request wakes an idle host. Check `HostBridge::owed` before each wait. A C example using GLFW is in [access_host.c](https://github.com/qxuken/kui/blob/main/examples/c/tools/access_host.c).

```rust,no_run
# fn demo(ns_view: *mut std::ffi::c_void, core: &mut kui_core::Core) {
let mut access = unsafe { kui_access::HostBridge::attach(ns_view) }.expect("a bridge");
// Each turn, before input: what a client asked for, as the events it raised.
for ev in access.apply(core) {
    let _ = ev;
}
// ...build and finish the frame...
access.publish(core);
# }
```

## Controls on an embedded surface

Attach one bridge to the host window. Mirror actionable parts of an
island in the window's HUD with stable keys, accessible names, roles
and state. Each frame, position them over the visible artwork in
window logical pixels. Route input once through the HUD and update a
shared model. Remove hidden targets and move focus to a remaining
control if needed.

The [moving island example](https://github.com/qxuken/kui/blob/main/crates/kui-access/examples/island.rs)
uses an AccessKit consumer in place of the native adapter. From a checkout,
run it headlessly to see the bounds and focus change.

```sh
cargo run -p kui-access --no-default-features --example island
```
