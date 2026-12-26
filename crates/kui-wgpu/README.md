# kui-wgpu

The wgpu renderer batches a `kui_core::DisplayList` into instanced draws in paint order.
Consecutive draws of the same texture share a binding and retain their own crops.
On the wgpu Metal path, long runs of solids or mask glyphs use specialized pipelines.
Short mixed runs use the general pipeline to limit draw calls.

On Macs with Apple GPUs and unified memory, `render_metal_drawable` can encode and present a
single pass directly on the renderer's Metal queue. It requires a Kui-owned
device with mapped frames and an atlas of at most 1024 × 1024. It writes
instances into up to three reusable shared buffers and uploads the changed
atlas region when the previous reader has finished. For the initial
256-wide atlas, Metal allocates the occupied shelf rows rounded up to a
power of two. A new shelf that exceeds this height triggers a full upload
into a taller texture. The CPU layout and sample positions stay unchanged.

The macOS-only dependency `kui-metal` owns the pipelines, atlas mirror
and command encoding. This crate owns the device, queue, presentation and
fallback. The `kui-metal` build translates the shared WGSL into Metal
source for two kinds of pass. The simpler shader handles borderless fills, glyphs and atlas images
with ordinary clips. It consumes the first 128 bytes of each quad record
and omits the identity transform, stretch and inner clip. A border, a
transformed or nested inner clip, a segment or a shadow selects the full
192-byte record and general shader for the whole pass. The device compiles
each pipeline on first use. Each reusable buffer has its own completion
handler to signal when the GPU has finished reading it.

When all three buffers are busy, the atlas exceeds the size limit, or
a supplied atlas has samples outside the recorded shelves, wgpu handles
that frame. The next eligible frame can use Metal again. If Metal fails
to create a pipeline or allocate resources, the renderer stays on wgpu
for its remaining lifetime.

Custom fragments, separate image textures, backgrounds supplied by the
runner, group compositing and backdrop effects use wgpu. Direct Metal
windows defer the wgpu layouts, samplers, shader, pipelines, atlas texture and frame buffers
until a fallback or capture needs them. Set `KUI_NATIVE_METAL=0` before
opening a window to use wgpu throughout.

The private macOS runner only encodes direct draws, including on the wgpu
fallback path. When using Metal alone outside validation runs, it skips
creating wgpu's indirect command validation pipelines. Set
`WGPU_VALIDATION_INDIRECT_CALL=1` to restore eager setup. Public GPU and
renderer constructors retain wgpu's settings. Before adding indirect
commands or exposing the runner's device to application code, switch the
runner back to the ordinary renderer constructor.

kui splits a UI into a model that lays out and paints into a display list (`kui-core`), a renderer that puts that list on screen (this crate) and a runner that owns the window and the event loop (`kui-native`, the one most apps use). Reach for `kui-wgpu` directly when you are writing your own runner: you already have a window, or an event loop, that `kui-native` does not fit. A `Renderer` owns one window's swapchain and a GPU copy of the core's glyph atlas; several windows share one device through `Gpu`.

## Install

```sh
cargo add kui-wgpu kui-core pollster
```

`wgpu` is re-exported as `kui_wgpu::wgpu`, so you build against the version this crate was.

## Example

Open a renderer on a window, then build, draw and present one frame at a time. `window` is anything wgpu can make a surface from, such as a `winit` window.

```rust
use kui_core::{Core, Size, TextStyle};
use kui_wgpu::{RenderError, Renderer};

fn run(
    window: impl Into<kui_wgpu::wgpu::SurfaceTarget<'static>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (width, height) = (800u32, 600u32);
    let mut renderer = pollster::block_on(Renderer::new(window, width, height))?;
    let mut core = Core::new();
    core.set_subpixel_text(renderer.subpixel_text());
    core.set_compact_sprites(true);

    loop {
        // On a resize event: renderer.resize(new_width, new_height);
        let scale = 1.0;
        let mut ui = core.frame(Size::new(width as f32, height as f32), scale);
        ui.text("Hello from a custom runner", TextStyle::new(24.0));
        ui.finish();

        let (list, atlas) = core.output();
        match renderer.render(list, atlas) {
            Ok(_report) => {}
            Err(RenderError::Reconfigure | RenderError::Validation) => {
                renderer.resize(width, height);
            }
            Err(RenderError::Skip) => {}
            Err(RenderError::DeviceLost) => break, // open a new Renderer
        }
    }
    Ok(())
}
```

## Without a window

A host that draws on a device of its own (a game engine, a 3D panel) opens a renderer with no surface and hands it a texture each frame; a test reads a frame back as straight RGBA.

```rust,no_run
use kui_wgpu::{Gpu, Renderer, wgpu};

fn shot(core: &mut kui_core::Core) -> Result<kui_wgpu::Capture, Box<dyn std::error::Error>> {
    let gpu = pollster::block_on(Gpu::windowless())?;
    let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm)?;
    let (list, atlas) = core.output();
    // Or each frame: renderer.render_to(list, atlas, &host_texture)?
    Ok(renderer.capture(list, atlas)?)
}
```

## Into a host's existing pass

A game that wants its world and Kui on one encoder uses `render_into`, then
`submit` after every host command has been recorded. `LoadOp::Load` preserves
the world. Backdrop blur uses an intermediate texture and needs a single-mip,
single-layer host texture with `COPY_SRC` to include the world in the blur.

Each renderer supports one outstanding recording. Finish it before drawing or
capturing another frame. If you abandon the frame, drop its encoder or command
buffer and call `renderer.discard_recording()`.

```rust,no_run
let (list, atlas) = core.output();
renderer.render_into(list, atlas, &mut encoder, &view, wgpu::LoadOp::Load)?;
renderer.submit(encoder.finish());
```

`Renderer::submit` also handles mapped frame slots, so the host must use it
rather than calling the queue directly. The complete Replicator Bloom game in
`examples/rust/apps/host_pass` demonstrates the pattern, behind the example's
own feature:

```sh
cargo run -p kui-native --example host_pass --features host-pass
```

## Streaming sprites

Enable `Core::set_compact_sprites(true)` when sending the display list to
kui-wgpu. Native windows already do this. Large `Recorder::sprites` batches
then use one draw with compact instances. A custom host that reads only
ordinary quads should leave the switch off. Use `Recorder::buffer` to
retain geometry across drawings and supply a custom vertex shader.

## Timing a render pass

For a single-pass frame use `Renderer::render_into_with_timestamps`
with `Some(wgpu::RenderPassTimestampWrites { ... })` on a device opened
with `TIMESTAMP_QUERY`. Submit through `Renderer::submit`, resolve the
query set and multiply the tick difference by the queue's timestamp
period to get nanoseconds. Timed frames with backdrop blur or opacity
groups are rejected to avoid reporting just part of the draw. The
[uncapped sprite benchmark](https://github.com/qxuken/kui/blob/main/crates/kui-runner/benches/sprites.rs)
shows batching the readback across a run.

## Where it fits

| Crate | What it is |
| --- | --- |
| [kui-core](https://crates.io/crates/kui-core) | The model: tree, layout, text, display list |
| [kui-wgpu](https://crates.io/crates/kui-wgpu) | This crate: the renderer |
| [kui-native](https://crates.io/crates/kui-native) | The windowed runner most apps use |
| [kui-derive](https://crates.io/crates/kui-derive) | `#[derive(Message)]` |
| [kui-lua](https://crates.io/crates/kui-lua), [kui-ffi](https://crates.io/crates/kui-ffi) | Lua and C bindings |

## Documentation

- API reference: <https://docs.rs/kui-wgpu>
- The book: <https://kui-book.qxuken.dev>
- Repository: <https://github.com/qxuken/kui>

## License

MIT
