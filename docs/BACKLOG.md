# Kui backlog

Reviewed against **0.1.0-alpha.94** on 2026-12-29.
[Execution plan](backlog/plan.md) · [Closed index](backlog/README.md) · [Archived reports](backlog/closed-2026-09.md) ·
[Original reports, profiles and reproduction steps](https://github.com/qxuken/kui/blob/57a82bd379436a19bcd4d83fe5f884afbefcc317/docs/BACKLOG.md)

**7 active items and 11 deferred.** [Batch 11](backlog/README.md#eleventh-batch-after-alpha94)
verified stable Metal colours in Carnet and Kawoosh after moving
between displays and unplugging the Odyssey. It also fixed reversed
typing when the Android keyboard marked an existing word.
[Batch 12](backlog/README.md#twelfth-batch-after-alpha94) closed the Kit
layout investigation as unreproduced. The [execution plan](backlog/plan.md#subsequent-assignments)
lists the remaining platform checks.

| Work | Scope |
| --- | --- |
| [Verification and investigations](#verification-and-investigations) | Hardware checks, intermittent failures and reports needing a reproduction |
| [Input and accessibility](#input-and-accessibility) | Host adapters, selection and assistive technology |
| [Performance](#performance) | Texture uploads |
| [Deferred work](#deferred-work) | Revisit only at the stated milestone or when a use case appears |

Use stable IDs. Keep the evidence and the next check with each item.
`!` marks a reported defect, `~` a missing capability and `.` an improvement
or investigation. On closure, move the report and outcome to the archive
and add its [index row](backlog/README.md). Keep partially delivered work
here under its original ID.

## Verification and investigations

### `.` F289 — Qualify the oldest supported phones and iPad configurations

**Batch 11.** The [Android emulator checks](backlog/closed-2026-09.md#eleventh-batch-after-alpha94)
verified the fixes for reversed typing and misplaced accessibility
targets on API 28, and for stale caret updates and the TalkBack test's
startup timing on API 35.

The [support matrix](mobile-support-matrix.md) separates emulator coverage
from hardware evidence. Record signed-build results on Android API 28 ARM64,
an A12 iPhone on iOS 17.x and a second Android GPU family. Cover Japanese
candidate selection, autocorrection, spoken feedback and restoration.
Check the exact iOS 17.0 runtime and independent scenes on an iPadOS 17
Split View device. Preserve the [existing device results](mobile-readiness.md).

### `.` W16 — Check when a Windows build replaces the runner DLL

**Batch 10.** Cargo 1.100.1 kept the runner DLL beside the C hosts
after both Windows MSVC cross-builds in fresh directories. Standalone
`lua_panel` built a private copy without the runner. That DLL
lacked 23 of the 71 distinct Kui symbols imported by the two hosts
and panel, including `kui_run`. The profile-root DLL retained all 71.
Both sequences preserved the macOS library and both hosts started.
The [Windows smoke job](../.github/workflows/smoke.yml) now starts both
hosts after each example build. Record a native Windows result.

The [release guide](releasing.md) explains the case that did overwrite
the library on both targets. Building `kui-ffi` directly without default
features replaced the profile-root library and removed `kui_run`.
Rebuilding with defaults restored it. Keep explicit runnerless builds
in a separate target directory.

### `.` F244 — Isolate intermittent Vulkan loader failures on Windows

Parallel kui-wgpu capture tests failed in 3 of 20 runs on an RTX 5080 with
`WGPU_BACKEND=vulkan`. Serial execution and DX12 passed. Locking instance
creation alone did not help. The [Windows diagnostic](windows-vulkan-loader.md)
runs parallel and serial Vulkan, parallel DX12 and a probe under load.
Its 17 capture tests passed on Metal. Collect loader logs on two Windows
machines before deciding whether to serialize more calls.

## Input and accessibility

### `!` W19 — Track file drags on Windows and Linux

**Linux probes passed, Windows desktop pending, 2026-12-29.** The
[Linux receivers](../crates/kui-native/src/linux_drop.rs) listen for
XDnD positions on X11 and file offers and motion on Wayland. The
[platform probes](adr/0031-a-drop-zone-is-a-row-and-the-files-are-an-event.md#platform-checks-2026-12-28)
used GTK file drags at 1× and 2×. Xvfb preserved the release point after
a rapid pointer move. Nested Weston delivered a delayed URI list after
release. Both receivers reported cancellation on exit and one drop after
re-entry.

The [Windows target](../crates/kui-native/src/windows_drop.rs) uses OLE
client points. Batch 10 made the OLE receiver reject callbacks after
pane retirement. A hidden-window COM test and the two-zone example
cross-compiled for MSVC. The headless replay checked a release at x=340
after the last hover at x=300. On a Windows desktop, run
`cargo run -p kui-native --example drop -- --two-zones` at 1× and 2×.
Start outside, cross both zones, leave, return and release in Right.
Verify Copy feedback, cancellation, one drop at the release point and
cleanup on close. The [headless replay](../examples/rust/features/drop.rs)
checks the event sequence independently of the platform.

### `.` F272 — Distinguish trackpads from wheels in GLFW and SDL3

**Partial, 2026-12-29.** The [GLFW and SDL3 adapters](adr/0038-a-scroll-gesture-latches-its-target.md#embedded-glfw-and-sdl3-hosts-f272-2026-12-28)
accept a scale and a new-contact flag per scroll event. A synthetic
AppKit trace started with a whole delta and redirected momentum on
the next contact. The [pointer tests](../examples/c/tools/pointer.c)
replay 23 logical points of Wayland motion through both adapters and
the runner's pixel path at 2×.

The [AppKit probe](../scripts/scroll-probe.m) recorded 1,863 physical
trackpad events at 2×. Both hinted paths matched the core throughout.
A replay with a simulated pointer crossing verified a fast handoff at
1× and 2×. The live crossings were outside the 200 ms window. The wheel
produced fractional lines. SDL's Cocoa conversion rounded 0.100006 to 1,
moving 48 points instead of 4.8. Supplying the original delta in the
replay restored the expected distance.

Repeat on a physical trackpad on macOS and Wayland. Begin on the inner
list, move the pointer to the outer list during momentum and start a new
swipe there without pausing. Compare travel with the native runner at
1× and 2× and confirm a wheel still advances by one notch. Record the
source metadata available to each host and the result without hints.

### `.` F274 — Expose scroll areas to VoiceOver

**Batch 12.** The [workspace adapter](../third_party/accesskit/macos/README.md)
now exposes `AXScrollArea`, contents and four directional actions. The
[strict AppKit test](../scripts/ax-scroll-probe.m) passed the localized
role, both axes, child identity, reveal and focus on macOS 27.2.1.
The [portable test](../crates/kui-access/tests/scroll_area.rs) also passed.

Run the [VoiceOver listening check](adr/0001-accessibility-as-data.md#scroll-areas-on-macos-f274-2026-12-28).
Confirm the spoken role, use the Actions menu to scroll in both
directions and follow focus onto a named child.

## Performance

### `.` W21 — Measure full-frame texture upload overhead

**Measured on Metal and MoltenVK, 2026-12-28.** The
[paired 1080p runs](stream-upload.md) separated app copy, staging,
submission and waiting. Reusable staging saved 583–594 µs in staging
plus submission on Metal and 0.3–2.4 µs on MoltenVK. All readbacks matched.

The [benchmark](../crates/kui-wgpu/benches/stream_upload.rs) now draws
with three frames in flight. All six final readbacks matched in the
Metal check. The reusable buffers added 23.73 MiB. Metal did not report
allocator totals. Compare sustained frame time and memory on native
Vulkan and DX12 on the same GPU before changing the renderer.

## Deferred work

### `.` C101 — Share keyboard range selection across bindings

[Kit](../addons/kit/src/data.tl) maintains its own anchor. When another
consumer needs it, support Shift with arrows, Home, End and Page keys in
list and table composites. Keep selection ownership with the app.

### `.` C102 — Search a channel column for type-ahead

The perf inspector deferred this shortcut. Kit uses `on_typeahead`.
Wait for a channel-backed table that needs built-in prefix search, then
test case handling and wraparound from the focused row.

### `.` C12 — Wrap a column

[Current tests](../crates/kui-core/tests/wrap_layout.rs) cover row-only
wrapping. Wait for a concrete layout to decide whether definite widths
suffice or cross-axis sizing needs another pass.

### `.` V3 — Add line caps and arrowheads

Wait for an animated endpoint where a separate polygon cannot track the
stroke conveniently. Check cap geometry and hit testing together.

### `.` V4 — Sample the framebuffer behind a custom fragment

Boxes support backdrop blur and fragments can sample an image. Wait for
a custom effect that needs the underlying framebuffer, then measure the
bounded copy and clipping cost.

### `.` V5 — Add fragment blending modes

Wait for a glow that needs additive blending. Check overlapping glows
and the cost of the extra pipeline.

### `.` V6 — Upload changed regions and downsample streams

[Static image levels](adr/0044-an-image-drawn-smaller-is-drawn-from-a-level.md)
shipped. Wait for a stream with small changing regions or sustained
minification. Compare dirty rectangles and GPU mipmaps against full uploads.

### `.` C160 — Measure the cost of host hit testing when enabled

If a host profile implicates blocker collection, add armed and unarmed
benchmarks for plain and transformed boxes before changing storage.

### `.` E4 — Preserve example space when reopening the dock

The [harness](../examples/devtools/src/lib.rs) sizes for the initial dock.
If this affects a demo, launch `button` with `--dock off`, open the panel
and keep the content usable without repeated window growth.

### `.` F168 — Assess window-level screen capture exclusion

Wait for an app requirement. Check the actual capture paths on each target
before promising any protection. Keep the decision separate from password
masking and secure keyboard entry.

### `.` DX37 — Plan the 0.2 focus naming migration

The [Lua binding](../crates/kui-lua/src/lib.rs) exposes the focused node
key in `env.focus` and window focus in `env.focused`. Revisit the R7
deprecation at 0.2. Preserve both readings and publish migration examples
across bindings before removing the old spelling.
