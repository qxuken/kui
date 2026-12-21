# kui-dx11

The default renderer for Kui on Windows. The `kui-native` crate
includes the Windows-only dependency through its default `dx11`
feature. From a checkout, try

```powershell
cargo run --release -p kui-native --example fragment
cargo run --release -p kui-native --example backdrop_blur
```

The build translates the core WGSL to Shader Model 5.0. When the Windows
SDK's `fxc.exe` is available, it embeds precompiled quad, blur and
wallpaper shaders. Set `KUI_DX11_FXC` to point to an alternate SDK.
If the compiler is absent, the build embeds HLSL and Windows compiles
it on first use. Registered WGSL fragments compile on first use in both
builds. An application does not need the SDK installed at runtime.

## Rendering

The standalone and pumped runners open the first hardware adapter
supporting feature level 11.0. Each window or popup has its own DXGI
flip swapchain, presentation wait and glyph atlas. The device, immediate
context, image textures and compiled fragments are shared across the
session. Windows use a premultiplied, flip-sequential DirectComposition
swapchain. The default queue uses two buffers and one frame in flight.
Opaque windows clear to full alpha and can use a flip-discard HWND
swapchain if the composition visual cannot be attached. Translucent
windows need the visual to preserve transparency.

Opacity groups use two alternating picture textures. Nested groups draw
before their parents. A group receives grayscale coverage for LCD text
so its transparent pixels can composite over any background. A backdrop
blur copies only its affected region out of the current target, then
downsamples, filters on each axis and composites through the rounded clip.
Both renderers use the plans, shader sources and instances in `kui-core`.

Captures and recordings use a separate windowless D3D11 device, created
on first use. A queued readback keeps its capture device alive, even
if a later submission fails and new captures switch to wgpu. A capture
leaves the window's pending glyph edits intact. When a window falls back,
wgpu replays the current list before changing the glyph atlas for the next
frame and prepares any wallpaper on the new device.

## Selection and pacing

Set `KUI_NATIVE_DX11=0` to start on wgpu for an A/B comparison. Explicit `WGPU_BACKEND`,
D3D12 presentation or wgpu validation settings also select wgpu.
Device, swapchain, shader compilation or rendering failures release the
session's D3D11 surfaces and reopen all windows on wgpu. The session stays
there. This recovery can take hundreds of milliseconds.

For one continuously animating window with the default queue depth,
the runner waits for DXGI after presentation. When recent CPU work is
light it reserves part of the remaining interval before sampling input.
That extra wait is bounded by 60% of a refresh and 2.4 ms. It shrinks
as the recent peak work rises. Pumped loops, idle windows and concurrent
windows skip this scheduling step. `KUI_FRAME_PACING=0` disables it.

On some hybrid systems the early wait and delay cause a light animation
to miss every other refresh. After three consecutive waits longer than
1.5 refresh periods, the runner uses the window's display clock for the
rest of that animation. It waits for vertical blank before sampling input
and acquires the DXGI slot after layout. That frame uses `Present(0)`
because the display already set its cadence. The queue stays one frame
deep. If the output is unavailable or the wait fails, the runner resumes
the normal `Present(1)` schedule. A break in pacing or a change of
refresh rate resets the decision.

The runner also measures view construction, layout and post-submit CPU
work over the last eight frames. When publishing a large accessibility
tree takes a sustained share of the budget, a display tick precedes
publication. Input can arrive during that work. The runner still sends
every changed node and uses a single presentation slot.

When view construction and layout alone use half the budget in six
of eight frames, the runner can overlap a second present with the
previous frame. A smaller sustained build must also have missed a
slot. The composition swapchain keeps two buffers. Once DXGI has
granted the extra slot, the surface holds it in reserve during ordinary
rendering so returning to scrolling does not add a refresh of latency.
An explicit `Launcher::frame_latency(1)` or `KUI_FRAME_LATENCY=1`
keeps a strict one-frame limit, including during heavy builds. The
automatic policy requires eight consecutive eligible frames at the
current refresh rate before it can allow a second present.

On single-processor-group systems with unequal L3 caches, the runner
uses a Windows CPU set preference for these expensive frames. It
prefers the largest shared cache, respects existing affinity and CPU
set selections, and releases its preference when the frame ends.
The same single-window and pacing controls apply to both optimizations.

## Verification

Run on an interactive Windows desktop with a hardware GPU.

```powershell
$env:KUI_REQUIRE_GPU = '1'
cargo test -p kui-dx11 -p kui-native -p kui-access --lib
cargo test -p kui-native --test windows_dx11 --test windows_pacing --test windows_lifecycle --test capture
```

The pixel test renders identical lists and glyphs at 100%, 150% and
200% scale on D3D11 and wgpu. It allows one level of rounding per
channel. The window tests cover resizing, a blur appearing and
disappearing, opening and closing child windows and popups. With
`KUI_REQUIRE_GPU=1` and the default renderer, the pacing test also
forces a DX11 failure and checks text readback after wgpu takes over.
Set `KUI_LOSE_DEVICE` to elapsed seconds to exercise session recovery
in an application.
