//! wgpu renderer for kui: batches a [`kui_core::DisplayList`] into instanced draws.
//!
//! kui splits a UI into a model that lays out and paints into a display
//! list (`kui-core`), a renderer that puts that list on screen (this
//! crate) and a runner that owns the window and the event loop
//! (`kui-native`, the one most apps use). Reach for `kui-wgpu` directly
//! when you are writing your own runner: you already have a window, or an
//! event loop, that `kui-native` does not fit.
//!
//! A [`Renderer`] owns the swapchain of one window — or none, drawing
//! into textures a host hands it — and a GPU copy of the core's glyph
//! atlas, kept in step with the atlas it is handed each frame. Rounded rectangles, borders, shadows, glyphs and images are all
//! instances of the same quad. Metal specializes long solid and mask runs.
//! Short mixed runs share the general pipeline. Adjacent texture quads
//! with the same binding share a draw. Large hollow outlines
//! use disjoint scissors to avoid shading their transparent interiors.
//! Several windows share one device through [`Gpu`].
//!
//! # Example
//!
//! A runner's whole life with the renderer: open it on a window, tell the
//! core whether subpixel text will render, then build, draw and present
//! one frame at a time. `window` is anything wgpu can make a surface
//! from, such as a `winit` window.
//!
//! ```rust,no_run
//! use kui_core::{Core, Size, TextStyle};
//! use kui_wgpu::{RenderError, Renderer};
//!
//! fn run(
//!     window: impl Into<kui_wgpu::wgpu::SurfaceTarget<'static>>,
//! ) -> Result<(), Box<dyn std::error::Error>> {
//!     let (width, height) = (800u32, 600u32);
//!     let mut renderer = pollster::block_on(Renderer::new(window, width, height))?;
//!     let mut core = Core::new();
//!     core.set_subpixel_text(renderer.subpixel_text());
//!
//!     loop {
//!         // When the windowing library reports a new size:
//!         // renderer.resize(new_width, new_height);
//!
//!         // Build the frame through the core, in logical pixels.
//!         let scale = 1.0;
//!         let viewport = Size::new(width as f32 / scale, height as f32 / scale);
//!         let mut ui = core.frame(viewport, scale);
//!         ui.text("Hello from a custom runner", TextStyle::new(24.0));
//!         ui.finish();
//!
//!         // Draw it. The atlas is `&mut` so the renderer can clear its dirty flag.
//!         let (list, atlas) = core.output();
//!         match renderer.render(list, atlas) {
//!             Ok(report) => {
//!                 let _blocked_on_vsync_ms = report.vsync_wait_ms;
//!             }
//!             Err(RenderError::Reconfigure | RenderError::Validation) => {
//!                 renderer.resize(width, height);
//!             }
//!             Err(RenderError::Skip) => {}
//!             Err(RenderError::DeviceLost) => {
//!                 // Open a new `Renderer` (and a new device) and carry on.
//!                 break;
//!             }
//!         }
//!     }
//!     Ok(())
//! }
//! ```
//!
//! # Where to look
//!
//! - [`Renderer`]: one window's swapchain, pipelines and atlas texture.
//! - [`Renderer::render`]: a display list in, a presented frame (or a
//!   [`RenderError`]) out.
//! - [`Renderer::resize`]: reconfigure after the window changed size.
//! - [`Renderer::subpixel_text`]: what to pass to `Core::set_subpixel_text`.
//! - [`Gpu`]: the device, queue and adapter that windows share;
//!   [`Renderer::new_in`] opens a second window on it.
//! - [`Renderer::windowless`] on [`Gpu::windowless`] or a host's own
//!   [`Gpu`]: no window; [`Renderer::render_to`] draws a frame into a
//!   texture the host owns, for a host compositing kui with content of
//!   its own (backlog C55). [`Renderer::render_into`] instead records into
//!   the host's existing pass, with [`Renderer::submit`] finalizing the
//!   world and UI together (backlog F286; `examples/rust/apps/host_pass`).
//! - [`Renderer::capture`]: a frame read back as straight RGBA
//!   ([`Capture`]), what a test or a screenshot wants; in two halves,
//!   [`Renderer::capture_begin`] and [`PendingCapture::wait`], for a
//!   recording that waits on another thread.
//! - [`RenderError`]: what each failed frame asks the runner to do next.
//! - [`DEFAULT_FRAME_LATENCY`] and [`Renderer::set_frame_latency`]: how
//!   many frames may queue ahead of the one on screen.
//! - [`wgpu`] is re-exported, so a runner builds against the same version
//!   this crate was.
//!
//! # Subpixel text
//!
//! Where the device offers dual-source blending (Metal, DX12, most Vulkan)
//! the pipeline blends per channel, which is what LCD subpixel glyphs need.
//! Elsewhere it falls back to ordinary alpha blending and the core should
//! rasterize grayscale masks instead, which is what
//! [`Renderer::subpixel_text`] tells it.
//!
//! The book: <https://kui-book.qxuken.dev>. Repository:
//! <https://github.com/qxuken/kui>.

// Checking wgpu's nested backend types for Send exceeds the default limit.
#![recursion_limit = "256"]

pub use wgpu;

mod backdrop;
mod batches;
mod groups;
#[cfg(target_os = "macos")]
mod metal;
mod outline;
mod sprites;

use kui_core::atlas::GlyphAtlas;
use kui_core::gpu::{Globals, Instance, instance_of, shader as preprocess_shader};
use kui_core::{DisplayList, Quad, QuadKind};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

/// One fragment's parameters as the shader takes them — the sixteen
/// floats and the texel rect of its `image`, laid out as the epilogue's
/// `KuiFragmentParams` — padded out to the device's dynamic-offset
/// alignment so a frame's draws can share one buffer and pick their slot
/// by offset.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FragmentParams {
    params: [f32; 16],
    /// `FragmentIn::image`: `[x, y, w, h]` in the texture bound at group 0
    /// for this draw — the atlas, or the image's own; zero with none.
    image: [f32; 4],
}

/// The GPU objects an app's windows share: one instance, adapter, device and queue.
///
/// Two devices cannot see each other's buffers or textures, so every
/// window of an app draws through the same `Gpu`. A single-window app
/// never names it: [`Renderer::new`] opens a private one. A second window
/// takes the first renderer's [`Renderer::gpu`] and opens through
/// [`Renderer::new_in`]. Cloning a `Gpu` clones a handle to the same
/// device.
#[derive(Clone)]
pub struct Gpu(std::sync::Arc<GpuInner>);

#[derive(Default)]
struct DevicePolicy {
    #[cfg(windows)]
    runner_waits: bool,
    private_dx12: bool,
}

impl DevicePolicy {
    fn limits(&self, backend: wgpu::Backend) -> wgpu::Limits {
        let mut limits = wgpu::Limits::default();
        if self.private_dx12 && backend == wgpu::Backend::Dx12 {
            // D3D12 allocates the whole descriptor heap up front. A
            // cached image takes two descriptors (globals and texture),
            // shared across its draws. Leave room for over 100k image
            // bindings across windows, plus frame and effect bindings.
            limits.max_non_sampler_bindings = 1 << 18;
        }
        limits
    }
}

type FragmentCache = std::collections::HashMap<
    (u64, wgpu::TextureFormat),
    std::sync::Arc<std::sync::OnceLock<wgpu::RenderPipeline>>,
>;
type FramePipelines = std::collections::HashMap<u64, wgpu::RenderPipeline>;
// A recording holds each image revision until submit. A concurrent window
// can reuse the same pixels, but must allocate to publish different pixels.
type ImageReads = Vec<std::sync::Arc<u32>>;
type ImageCache = std::collections::HashMap<u64, std::sync::Arc<ImageTexture>>;
type TextureBinds = std::collections::HashMap<u64, TextureBind>;

struct GpuInner {
    #[cfg(windows)]
    runner_waits: bool,
    /// Changes when another renderer can hold a stale texture binding.
    texture_epoch: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    image_uploads: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    texture_map_locks: std::sync::atomic::AtomicUsize,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// What it was opened for ([`Gpu::new_with`]).
    options: GpuOptions,
    /// Whether a surface on this device can be presented with alpha at
    /// all: everywhere but Windows, and there only on D3D12 presenting
    /// through a composition visual ([`see_through_by_visual`]).
    alpha: bool,
    dual_source: bool,
    /// Whether a frame's instances and globals are written into mapped
    /// buffers rather than copied in by `write_buffer` ([`FrameSlot`]).
    mapped_frames: bool,
    /// Only Metal devices opened here can submit directly and compile on
    /// worker threads. A host may rely on a thread-local validation scope.
    #[cfg(target_os = "macos")]
    owned_metal: bool,
    /// One pipeline per registered fragment per surface format, built the
    /// first time a frame draws it (about 0.2 ms, paid once) and shared by
    /// every window on this device, dropped when a frame's list says the
    /// handle is gone (`dropped_fragments`). Only the lookup holds the map
    /// lock. Each distinct handle initializes its pipeline independently.
    fragment_pipelines: std::sync::Mutex<FragmentCache>,
    /// One texture per texture-backed image, uploaded the first time a
    /// frame on this device draws it and again when its revision moves,
    /// shared by every window like the pipelines above, dropped when the
    /// core says the handle is gone.
    textures: std::sync::Mutex<ImageCache>,
    /// Immutable sprite vertex buffers are independent of the surface format.
    sprite_geometry: sprites::Geometry,
    /// Set by the device's lost callback: a driver update, a GPU reset, a
    /// hang the OS answered by removing the device. Nothing on it works
    /// again; a shell opens a new one ([`Gpu::lost`]).
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// A texture-backed image on the device: the texture, and what was
/// uploaded into it. A size change or an update while another window
/// is recording creates a new texture and invalidates stale bindings.
struct ImageTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    /// Shared by prepared frames through submission. The mutex keeps the
    /// check for active readers and the following upload atomic.
    rev: std::sync::Mutex<std::sync::Arc<u32>>,
}

impl ImageTexture {
    fn matches(&self, px: &kui_core::display::TexturePixels) -> bool {
        self.width == px.width && self.height == px.height
    }
    fn acquire(
        &self,
        gpu: &Gpu,
        px: &kui_core::display::TexturePixels,
        reads: &mut ImageReads,
    ) -> bool {
        let mut rev = self.rev.lock().unwrap_or_else(|e| e.into_inner());
        if **rev != px.rev {
            let Some(current) = std::sync::Arc::get_mut(&mut rev) else {
                return false;
            };
            upload_image(gpu, &self.texture, px);
            *current = px.rev;
        }
        reads.push(rev.clone());
        true
    }
}

// Keep the profiler's window/frame correlation without allocating a
// temporary String for each encoder and render pass. Two u64 values
// need at most 40 decimal digits, plus the 18 bytes of punctuation/text.
fn format_label(storage: &mut [u8; 64], window: u64, frame: u64) -> &str {
    use std::io::Write;
    let mut remaining = &mut storage[..];
    write!(remaining, "kui.window.{window}.frame.{frame}").unwrap();
    let used = 64 - remaining.len();
    std::str::from_utf8(&storage[..used]).unwrap()
}

/// How a [`Gpu`] is opened: what its surfaces must be able to do, decided
/// before the first one exists because some of it is the instance's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GpuOptions {
    /// Its surfaces may be presented with alpha ([`Renderer::new_in_with`],
    /// [`Renderer::transparent`]), so a window shows what is behind it
    /// where a frame paints nothing (backlog F126). On Windows this
    /// presents D3D12 through DirectComposition
    /// (`Dx12SwapchainKind::DxgiFromVisual`), the one D3D12 swapchain that
    /// takes alpha, instead of a swapchain on the window's handle — where
    /// [`see_through_by_visual`] says the window was made for it, and
    /// nowhere else, so there the surfaces stay opaque otherwise; nothing
    /// changes on other platforms. Off by default, so an opaque app keeps
    /// the swapchain it always had.
    pub transparent: bool,
}

impl GpuOptions {
    /// Options whose surfaces may be transparent ([`Self::transparent`]).
    pub fn transparent(transparent: bool) -> Self {
        Self { transparent }
    }
}

/// Whether a see-through window on Windows is presented by D3D12 through
/// a DirectComposition visual — the one way its translucent pixels show
/// what is behind it (backlog F126, RG150). Read from the process's
/// environment once, so the two things it decides cannot disagree: the
/// runner creates the window with no GDI surface of its own
/// (`WS_EX_NOREDIRECTIONBITMAP`) only when it is true, and
/// [`Gpu::new_with`] under [`GpuOptions::transparent`] presents through a
/// visual only when it is true. A window with a GDI surface under a
/// visual composites its translucent pixels over that surface's black;
/// a window with no surface and a swapchain on its handle draws nothing.
/// When it is false a transparent window is opaque, and
/// [`Renderer::transparent`] says so. Only Windows reads it.
///
/// See [`see_through_by_visual_with`] for what the two variables say.
pub fn see_through_by_visual() -> bool {
    static DECIDED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DECIDED.get_or_init(|| {
        // `var`, not `var_os`: wgpu reads both this way, so a value that
        // is not Unicode is unset here as it is there.
        see_through_by_visual_with(
            std::env::var("WGPU_BACKEND").ok().as_deref(),
            std::env::var("WGPU_DX12_PRESENTATION_SYSTEM")
                .ok()
                .as_deref(),
        )
    })
}

/// [`see_through_by_visual`] from the values of `WGPU_BACKEND` and
/// `WGPU_DX12_PRESENTATION_SYSTEM` (`None` for unset), each parsed the
/// way wgpu parses it:
///
/// - `WGPU_BACKEND` unset is D3D12 alone, which is what kui opens on
///   Windows; set, it must list D3D12 (`dx12` or `d3d12`, in wgpu's
///   comma-separated, case-insensitive list). A list naming others too
///   is narrowed to D3D12 for a transparent device ([`Gpu::new_with`]),
///   so the window this decided on is the one the device presents to.
/// - `WGPU_DX12_PRESENTATION_SYSTEM` naming the handle (`hwnd`,
///   `DxgiFromHwnd`) is a swapchain on the window's handle, which takes
///   no alpha; unset, naming the visual (`visual`, `DxgiFromVisual`), or
///   a value wgpu does not recognise leaves kui's choice, the visual.
pub fn see_through_by_visual_with(backend: Option<&str>, presentation: Option<&str>) -> bool {
    let d3d12 =
        backend.is_none_or(|b| wgpu::Backends::from_comma_list(b).contains(wgpu::Backends::DX12));
    // Untrimmed, as wgpu matches it (`Dx12SwapchainKind::from_env`).
    let hwnd =
        presentation.is_some_and(|p| matches!(p.to_lowercase().as_str(), "dxgifromhwnd" | "hwnd"));
    d3d12 && !hwnd
}

impl Gpu {
    /// Opens a device that can present to `target`, and returns the
    /// surface it was chosen for.
    ///
    /// The first window's surface has to exist before an adapter can be
    /// picked, so it comes back with the device; later windows get theirs
    /// from [`Gpu::create_surface`]. Most runners call [`Renderer::new`]
    /// instead, which does both and builds the renderer. On Windows only
    /// the D3D12 backend is enabled unless `WGPU_BACKEND` names another;
    /// for [`GpuOptions::transparent`], a list naming D3D12 among others
    /// is narrowed to it ([`see_through_by_visual_with`]).
    pub async fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
    ) -> Result<(Self, wgpu::Surface<'static>), Box<dyn std::error::Error>> {
        Self::new_with(target, GpuOptions::default()).await
    }

    /// [`Gpu::new`] with `options`: what every surface opened on this
    /// device must be able to do.
    pub async fn new_with(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        options: GpuOptions,
    ) -> Result<(Self, wgpu::Surface<'static>), Box<dyn std::error::Error>> {
        Self::with_surface(
            target.into(),
            options,
            Self::instance_descriptor(options),
            |gpu, surface| async { Ok((gpu, surface)) },
        )
        .await
    }

    async fn with_surface<T, F>(
        target: wgpu::SurfaceTarget<'static>,
        options: GpuOptions,
        desc: wgpu::InstanceDescriptor,
        finish: impl Fn(Self, wgpu::Surface<'static>) -> F,
    ) -> Result<T, Box<dyn std::error::Error>>
    where
        F: Future<Output = Result<T, Box<dyn std::error::Error>>>,
    {
        report_faults();
        let try_backend = |desc, target| {
            let finish = &finish;
            async move {
                let (gpu, surface) = Self::open_surface(
                    wgpu::Instance::new(desc),
                    target,
                    options,
                    DevicePolicy::default(),
                )
                .await?;
                finish(gpu, surface).await
            }
        };
        #[cfg(target_os = "android")]
        let target = match target {
            wgpu::SurfaceTarget::DisplayAndWindow(window)
                if desc
                    .backends
                    .contains(wgpu::Backends::VULKAN | wgpu::Backends::GL) =>
            {
                // Android's Vulkan loader connects the native window when it
                // creates a surface. Run renderer setup on it too, and drop
                // it on failure before EGL connects to the same window.
                let window: std::sync::Arc<dyn wgpu::DisplayAndWindowHandle> = window.into();
                let vulkan = wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::VULKAN,
                    ..Self::instance_descriptor(options)
                };
                let vulkan_error = match try_backend(vulkan, window.clone().into()).await {
                    Ok(opened) => return Ok(opened),
                    Err(error) => error,
                };
                let gl = wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::GL,
                    ..desc
                };
                return try_backend(gl, window.into())
                    .await
                    .map_err(|error| format!("Vulkan: {vulkan_error}; GLES: {error}").into());
            }
            target => target,
        };
        try_backend(desc, target).await
    }

    async fn open_surface(
        instance: wgpu::Instance,
        target: wgpu::SurfaceTarget<'static>,
        options: GpuOptions,
        policy: DevicePolicy,
    ) -> Result<(Self, wgpu::Surface<'static>), Box<dyn std::error::Error>> {
        let surface = instance.create_surface(target)?;
        let gpu = Self::open(instance, Some(&surface), options, policy).await?;
        Ok((gpu, surface))
    }

    /// Opens a device with no window to present to, for
    /// [`Renderer::windowless`]: a host that draws kui into textures of its
    /// own, a test, or [`Renderer::capture`] in a process with no window
    /// (backlog C55).
    ///
    /// The adapter is wgpu's default with no surface to be compatible
    /// with, on the backends [`Gpu::new`] would use. Fails where there is
    /// no adapter at all — a CI container with no GPU and no software
    /// Vulkan, say.
    pub async fn windowless() -> Result<Self, Box<dyn std::error::Error>> {
        report_faults();
        let options = GpuOptions::default();
        let instance = wgpu::Instance::new(Self::instance_descriptor(options));
        Self::open(instance, None, options, DevicePolicy::default()).await
    }

    /// A `Gpu` over a device the host opened itself — a game engine's —
    /// so a [`Renderer::windowless`] on it draws into the host's textures
    /// ([`Renderer::render_to`]) and kui's frames share its queue.
    ///
    /// What kui would have asked of the device it reads from the device:
    /// per-channel blending where `DUAL_SOURCE_BLENDING` is enabled (pass
    /// [`Renderer::subpixel_text`] on to the core), mapped frame buffers
    /// on Metal where `MAPPABLE_PRIMARY_BUFFERS` is. kui sets no error
    /// handler and no lost callback on it, which are the host's, so
    /// [`Gpu::lost`] stays false: a host that hears its device go makes a
    /// new `Gpu` with the new one.
    pub fn from_parts(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        let features = device.features();
        let mapped_frames = adapter.get_info().backend == wgpu::Backend::Metal
            && features.contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS)
            && std::env::var("KUI_MAPPED_FRAMES").as_deref() != Ok("0");
        Self(std::sync::Arc::new(GpuInner {
            #[cfg(windows)]
            runner_waits: false,
            instance,
            adapter,
            device,
            queue,
            options: GpuOptions::default(),
            alpha: !cfg!(windows),
            dual_source: features.contains(wgpu::Features::DUAL_SOURCE_BLENDING),
            mapped_frames,
            #[cfg(target_os = "macos")]
            owned_metal: false,
            fragment_pipelines: Default::default(),
            textures: Default::default(),
            sprite_geometry: Default::default(),
            texture_epoch: Default::default(),
            #[cfg(test)]
            image_uploads: Default::default(),
            #[cfg(test)]
            texture_map_locks: Default::default(),
            lost: Default::default(),
        }))
    }

    /// Whether a device opened with `options` presents through a
    /// DirectComposition visual ([`see_through_by_visual`]).
    fn by_visual(options: GpuOptions) -> bool {
        cfg!(windows) && options.transparent && see_through_by_visual()
    }

    /// The descriptor for the instance a device opened with `options` lives on.
    fn instance_descriptor(options: GpuOptions) -> wgpu::InstanceDescriptor {
        // Every backend the build has, as wgpu defaults — but on Windows
        // D3D12 alone unless `WGPU_BACKEND` names another. An instance
        // keeps every backend it enumerated alive for as long as it lives,
        // so with all of them the process holds an OpenGL context and a
        // Vulkan instance it never draws with, both in the driver's
        // `nvoglv64.dll`; and wgpu, left to choose, took Vulkan over D3D12
        // here. Under a driver update that DLL faulted in present rather
        // than answer `DEVICE_LOST`, which ended the process; D3D12's
        // `nvwgf2umx.dll` reports the removal, and the shell reopens the
        // device (`Gpu::lost`).
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        // A swapchain made on the window's handle is opaque whatever it is
        // configured with; one presented through a composition visual
        // takes premultiplied alpha. Only when asked, and only where the
        // runner made the window for it: `see_through_by_visual` decides
        // both, from `WGPU_BACKEND` and `WGPU_DX12_PRESENTATION_SYSTEM`.
        let by_visual = Self::by_visual(options);
        if cfg!(windows) {
            if std::env::var("WGPU_BACKEND").is_err() {
                desc.backends = wgpu::Backends::DX12;
            } else if by_visual {
                // A list that names D3D12 among others, narrowed to it:
                // the window was made with no surface of its own, and
                // only D3D12 presents to such a window. Left to choose,
                // wgpu takes Vulkan first.
                desc.backends &= wgpu::Backends::DX12;
            }
        }
        if by_visual {
            desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        }
        desc
    }

    /// The adapter and device on `instance`, able to present to `surface`
    /// when there is one.
    async fn open(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'static>>,
        options: GpuOptions,
        policy: DevicePolicy,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let by_visual = Self::by_visual(options);
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: surface,
                ..Default::default()
            })
            .await?;
        // On Windows a surface takes alpha only through the visual, and
        // only D3D12 presents through one (the backends were narrowed to
        // it above; this is the check that they held).
        let backend = adapter.get_info().backend;
        let alpha = !cfg!(windows) || (by_visual && backend == wgpu::Backend::Dx12);
        // Per-channel blending for LCD subpixel text, when the device has it.
        let dual_source = adapter
            .features()
            .contains(wgpu::Features::DUAL_SOURCE_BLENDING);
        // A frame's instances and globals written straight into memory the
        // GPU reads (backlog C53), on Metal: every Apple GPU shares memory
        // with the CPU, and `write_buffer`'s copy wakes the blit engine,
        // which holds ~70 MB for as long as frames keep coming.
        let mapped_frames = backend == wgpu::Backend::Metal
            && adapter
                .features()
                .contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS)
            && std::env::var("KUI_MAPPED_FRAMES").as_deref() != Ok("0");
        let mut required_features = wgpu::Features::empty();
        required_features.set(wgpu::Features::DUAL_SOURCE_BLENDING, dual_source);
        required_features.set(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS, mapped_frames);
        let mut required_limits = policy.limits(backend);
        if cfg!(target_os = "android")
            && backend == wgpu::Backend::Gl
            && !adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
        {
            // GLES 3.0 can draw the quad pipelines with the WebGL 2 limits.
            required_limits =
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        }
        if cfg!(any(target_os = "ios", target_os = "android")) {
            // The quad shader uses locations 0..=13. iOS Metal can expose
            // 15 varyings, below wgpu's default request of 16.
            required_limits.max_inter_stage_shader_variables = 14;
        }
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_features,
                required_limits,
                // The default D3D12 heaps commit hundreds of MiB even
                // for a tiny window. Start small and let them grow.
                memory_hints: if backend == wgpu::Backend::Dx12
                    && (surface.is_some() || policy.private_dx12)
                {
                    wgpu::MemoryHints::MemoryUsage
                } else {
                    wgpu::MemoryHints::default()
                },
                ..Default::default()
            })
            .await?;
        // What goes wrong on the device is said, not swallowed: an error
        // outside a scope, and the loss of the device itself — remembered
        // too, so a frame can tell a dead device from a stale swapchain.
        device.on_uncaptured_error(std::sync::Arc::new(|e| eprintln!("kui: wgpu: {e}")));
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        device.set_device_lost_callback({
            let lost = lost.clone();
            move |reason, message| {
                if reason == wgpu::DeviceLostReason::Unknown {
                    eprintln!("kui: device lost: {message}");
                    lost.store(true, std::sync::atomic::Ordering::Release);
                }
            }
        });
        Ok(Self(std::sync::Arc::new(GpuInner {
            #[cfg(windows)]
            runner_waits: policy.runner_waits && backend == wgpu::Backend::Dx12,
            #[cfg(target_os = "macos")]
            owned_metal: backend == wgpu::Backend::Metal,
            instance,
            adapter,
            device,
            queue,
            options,
            alpha,
            dual_source,
            mapped_frames,
            fragment_pipelines: Default::default(),
            textures: Default::default(),
            sprite_geometry: Default::default(),
            texture_epoch: Default::default(),
            #[cfg(test)]
            image_uploads: Default::default(),
            #[cfg(test)]
            texture_map_locks: Default::default(),
            lost,
        })))
    }

    /// Whether the device is gone (a driver update or a GPU reset took it).
    ///
    /// Nothing on a lost device works again: open a new `Gpu` and a new
    /// renderer on it for every window. [`Renderer::render`] reports the
    /// same condition as [`RenderError::DeviceLost`].
    pub fn lost(&self) -> bool {
        self.0.lost.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Loses the device on purpose, as a driver update or a GPU reset
    /// would, so a runner can test its reopening path without one.
    ///
    /// On D3D12 the device is really removed (`ID3D12Device5::RemoveDevice`)
    /// and the loss lands on its next use through the lost callback, as a
    /// real one does; elsewhere the device is only marked lost.
    pub fn mark_lost(&self) {
        #[cfg(windows)]
        {
            use windows::Win32::Graphics::Direct3D12::ID3D12Device5;
            use windows::core::Interface;
            // SAFETY: the hal device is only read for its raw handle, and
            // `RemoveDevice` is what D3D12 offers for exactly this.
            let removed = unsafe {
                self.0
                    .device
                    .as_hal::<wgpu::hal::api::Dx12>()
                    .and_then(|d| d.raw_device().cast::<ID3D12Device5>().ok())
                    .map(|d| d.RemoveDevice())
            };
            if removed.is_some() {
                // The loss lands on the device's next use, through the
                // lost callback, as a real one does.
                return;
            }
        }
        self.0
            .lost
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// A surface for another window on the same instance, which is what
    /// [`Renderer::new_in`] draws into.
    pub fn create_surface(
        &self,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
    ) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError> {
        self.0.instance.create_surface(target)
    }

    /// What the device was opened for ([`Gpu::new_with`]).
    pub fn options(&self) -> GpuOptions {
        self.0.options
    }

    /// The wgpu instance the device was opened on.
    pub fn instance(&self) -> &wgpu::Instance {
        &self.0.instance
    }

    /// The adapter the device was requested from.
    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.0.adapter
    }

    /// The device, for a runner that creates resources of its own on it.
    pub fn device(&self) -> &wgpu::Device {
        &self.0.device
    }

    /// The queue the renderer submits to.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.0.queue
    }

    /// Whether this device blends per channel (dual-source blending), so
    /// LCD subpixel glyphs draw with per-channel coverage rather than
    /// their union.
    pub fn dual_source(&self) -> bool {
        self.0.dual_source
    }

    fn image_cache(&self) -> std::sync::MutexGuard<'_, ImageCache> {
        #[cfg(test)]
        self.0
            .texture_map_locks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0.textures.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn invalidate_texture_binds(&self) {
        self.0
            .texture_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    fn refresh_texture_binds(&self, seen: &mut u64, binds: &mut TextureBinds) {
        let epoch = self
            .0
            .texture_epoch
            .load(std::sync::atomic::Ordering::Acquire);
        if *seen != epoch {
            *seen = epoch;
            let cache = self.image_cache();
            binds.retain(|id, b| {
                cache
                    .get(id)
                    .is_some_and(|t| std::sync::Arc::ptr_eq(&b.texture, t))
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn retain_drawing(&self, images: &std::collections::HashSet<u64>, dl: &DisplayList) {
        {
            let mut cache = self.image_cache();
            let before = cache.len();
            cache.retain(|id, _| images.contains(id));
            if cache.len() != before {
                self.invalidate_texture_binds();
            }
        }
        let fragments: std::collections::HashSet<_> =
            dl.fragments.iter().map(|f| f.id.to_ffi()).collect();
        self.0
            .fragment_pipelines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(id, _), _| fragments.contains(id));
    }

    /// The texture for one texture-backed image, uploaded on first sight
    /// and whenever `rev` has moved past what the texture holds; a size
    /// change makes a new texture. `None` for a degenerate size, which
    /// draws nothing.
    fn image_texture(
        &self,
        id: u64,
        px: &kui_core::display::TexturePixels,
        reads: &mut ImageReads,
    ) -> Option<std::sync::Arc<ImageTexture>> {
        // Degenerate, or past what this device can hold in one texture
        // (8192 on many adapters, 16384 on Metal): draws nothing, which is
        // what the core says a texture-backed image that cannot be backed
        // does, rather than a validation error the device turns into a
        // panic.
        let max = self.0.device.limits().max_texture_dimension_2d;
        if px.width == 0 || px.height == 0 || px.width > max || px.height > max {
            return None;
        }
        let existing = self
            .image_cache()
            .get(&id)
            .filter(|t| t.matches(px))
            .cloned();
        if let Some(t) = &existing
            && t.acquire(self, px, reads)
        {
            return existing;
        }
        // No device calls under the shared cache lock. Another window
        // may have installed an equivalent texture while we were creating it.
        let texture = self.0.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("kui.image"),
            size: wgpu::Extent3d {
                width: px.width,
                height: px.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        upload_image(self, &texture, px);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let revision = std::sync::Arc::new(px.rev);
        let fresh = std::sync::Arc::new(ImageTexture {
            texture,
            view,
            width: px.width,
            height: px.height,
            rev: std::sync::Mutex::new(revision.clone()),
        });
        let mut cache = self.image_cache();
        if let Some(t) = cache.get(&id).filter(|t| t.matches(px)).cloned()
            && existing
                .as_ref()
                .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &t))
        {
            drop(cache);
            if t.acquire(self, px, reads) {
                return Some(t);
            }
            cache = self.image_cache();
        }
        reads.push(revision);
        if cache.insert(id, fresh.clone()).is_some() {
            self.invalidate_texture_binds();
        }
        Some(fresh)
    }

    /// Forgets a removed fragment's pipelines, one per surface format it
    /// was ever drawn in; the GPU frees them once no frame in flight
    /// holds one.
    fn drop_fragment_pipelines(&self, id: u64) {
        self.0
            .fragment_pipelines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(fid, _), _| *fid != id);
    }

    /// Forgets a removed image's texture; the GPU frees it once no bind
    /// group holds it.
    fn drop_image_texture(&self, id: u64) {
        if self.image_cache().remove(&id).is_some() {
            self.invalidate_texture_binds();
        }
    }

    /// The pipeline for one registered fragment, built on first sight and
    /// then shared by every window on this device. `source` is the app's
    /// WGSL, which the core already validated; it is wrapped in the same
    /// prelude and epilogue here, from `kui_core::fragment::module_source`,
    /// so what compiles is what was validated.
    ///
    /// The source is not validated again here: `Core::add_fragment` parsed
    /// and validated this exact module text with the same naga this wgpu
    /// carries, and refused a handle for anything that failed. A module
    /// that still does not compile is a kui bug, and reaches wgpu's own
    /// error handler like any other.
    fn fragment_pipeline(
        &self,
        id: u64,
        source: &str,
        format: wgpu::TextureFormat,
        layouts: &FragmentLayouts,
    ) -> wgpu::RenderPipeline {
        let cell = self
            .0
            .fragment_pipelines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry((id, format))
            .or_default()
            .clone();
        cell.get_or_init(|| {
            let device = &self.0.device;
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("kui.fragment"),
                source: wgpu::ShaderSource::Wgsl(kui_core::fragment::module_source(source).into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("kui.fragment"),
                layout: Some(&layouts.pipeline),
                vertex: wgpu::VertexState {
                    module: layouts.vertex(self),
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(instance_buffer_layout(&INSTANCE_ATTRS))],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(kui_core::fragment::ENTRY_POINT),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        // A fragment returns premultiplied colour, always over.
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        })
        .clone()
    }
}

// Direct Metal frames have their own bindings. Keep this cache separate
// from the frame slots so an atlas resize can rebuild slot bind groups
// without borrowing the rest of the renderer.
#[derive(Default)]
struct LazyBindings(std::sync::OnceLock<Bindings>);

impl LazyBindings {
    fn get(&self, gpu: &Gpu) -> &Bindings {
        self.0.get_or_init(|| Bindings::new(gpu.device()))
    }
}

struct Bindings {
    quad_layout: wgpu::PipelineLayout,
    bind_layout: wgpu::BindGroupLayout,
    /// The two samplers every group-0 bind group carries: linear at
    /// binding 2, nearest at 3.
    samplers: Samplers,
    /// What a fragment pipeline is built against: kui's vertex stage and
    /// the two-group layout. Built once per renderer, handed to the
    /// device's shared cache.
    fragment_layouts: FragmentLayouts,
    /// Group 1 of a fragment pipeline: its parameter slot in the frame
    /// slot's buffer, picked by dynamic offset.
    fragment_bind_layout: wgpu::BindGroupLayout,
}

impl Bindings {
    fn new(device: &wgpu::Device) -> Self {
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kui.globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("kui"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });

        let samplers = Samplers {
            linear: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("kui.linear"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            nearest: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("kui.nearest"),
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                ..Default::default()
            }),
        };

        // Fragments: one uniform slot per draw in the frame slot, picked by
        // dynamic offset, and the layout their pipelines are built
        // against. Each frame slot reserves room for at least sixteen
        // parameters. Pipelines are built on first use.
        let fragment_bind_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("kui.fragment.params"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(sprites::UNIFORM_SIZE as u64),
                    },
                    count: None,
                }],
            });
        let fragment_layouts = FragmentLayouts {
            vertex: Default::default(),
            pipeline: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("kui.fragment"),
                bind_group_layouts: &[Some(&bind_layout), Some(&fragment_bind_layout)],
                immediate_size: 0,
            }),
        };
        Self {
            quad_layout: pipeline_layout,
            bind_layout,
            samplers,
            fragment_layouts,
            fragment_bind_layout,
        }
    }
}

/// What building a fragment pipeline needs besides its own source: kui's
/// vertex stage, and the layout that puts the globals at group 0 and the
/// parameters at group 1.
struct FragmentLayouts {
    vertex: std::sync::OnceLock<wgpu::ShaderModule>,
    pipeline: wgpu::PipelineLayout,
}

impl FragmentLayouts {
    fn vertex(&self, gpu: &Gpu) -> &wgpu::ShaderModule {
        self.vertex.get_or_init(|| {
            gpu.device()
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("kui"),
                    source: wgpu::ShaderSource::Wgsl(preprocess_shader(gpu.dual_source()).into()),
                })
        })
    }
}

/// The instance attributes both pipelines read; one array so the vertex
/// layout cannot differ between them.
const INSTANCE_ATTRS: [wgpu::VertexAttribute; 13] = wgpu::vertex_attr_array![
    0 => Float32x2, 1 => Float32x2, 2 => Float32x4,
    3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
    6 => Float32x4, 7 => Float32x4, 8 => Float32x4,
    9 => Float32x4, 10 => Float32x4, 11 => Float32x4,
    12 => Float32x4,
];

/// The quad pipeline over `module` — the shader with per-channel blending
/// or without — into `format`, blended by `blend`.
fn quad_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    kind: i32,
) -> wgpu::RenderPipeline {
    let instance_attrs = INSTANCE_ATTRS;
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("kui.quads"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(instance_buffer_layout(&instance_attrs))],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("KUI_KIND", f64::from(kind))],
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn instance_buffer_layout(attrs: &[wgpu::VertexAttribute]) -> wgpu::VertexBufferLayout<'_> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Instance>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: attrs,
    }
}

impl std::fmt::Debug for Gpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gpu")
            .field("adapter", &self.0.adapter.get_info().name)
            .field("dual_source", &self.0.dual_source)
            .finish()
    }
}

struct QuadPipelines {
    general: wgpu::RenderPipeline,
    /// Only contiguous instances share a specialized draw, in paint order.
    specialized: Option<[wgpu::RenderPipeline; 2]>,
}

/// One window's renderer: its surface, the pipelines and a GPU copy of the core's glyph atlas.
///
/// Open one per window with [`Renderer::new`] (first window, on a device
/// of its own) or [`Renderer::new_in`] (another window on a shared
/// [`Gpu`]). Each frame, hand [`Renderer::render`] the display list and
/// atlas from `Core::output`; call [`Renderer::resize`] when the window
/// changes size. The crate root has the whole sequence.
pub struct Renderer {
    #[cfg(windows)]
    frame_ready: bool,
    gpu: Gpu,
    /// The window's surface; `None` for a [`Renderer::windowless`] one,
    /// which draws only into textures it is handed.
    surface: Option<wgpu::Surface<'static>>,
    /// The surface's configuration — or, windowless, the format the
    /// pipelines were built for and the size of the last target drawn.
    config: wgpu::SurfaceConfiguration,
    frame_label: Option<(u64, u64)>,
    #[cfg(target_os = "macos")]
    metal_encoder: Option<kui_metal::Encoder>,
    bindings: LazyBindings,
    blend: wgpu::BlendState,
    specialize: bool,
    quads: std::sync::OnceLock<QuadPipelines>,
    /// What frames draw from: one slot written by `write_buffer`, or on a
    /// device with mapped frames a ring of them (backlog C53).
    slots: Vec<FrameSlot>,
    /// The slot this frame writes and draws.
    slot: usize,
    /// A host encoder still references this renderer's mutable frame resources.
    recording: Option<ImageReads>,
    /// Per texture-backed image this window has drawn: the device's
    /// texture, and a bind group of this window's own — group 0 with that
    /// texture in the atlas's place and a globals copy whose `atlas_size`
    /// is the texture's. Only changes to the other uniforms need a write.
    texture_binds: TextureBinds,
    texture_epoch: u64,
    image_frame: u64,
    image_globals: Globals,
    image_globals_since: u64,
    #[cfg(test)]
    image_work: ImageWork,
    atlas_tex: Option<wgpu::Texture>,
    atlas_size: u32,
    atlas_epoch: u64,
    /// The atlas's `rev` the texture holds, for a renderer that does not
    /// own the atlas's `dirty` flag ([`Renderer::capture`]).
    atlas_rev: u64,
    /// Whose atlas that is ([`GlyphAtlas::id`]).
    atlas_id: u64,
    /// The texture the last capture drew into, kept for the next one of
    /// its size: a recording captures every frame, and the GPU orders the
    /// next frame's draw after the last one's copy out of it.
    #[cfg(not(target_arch = "wasm32"))]
    capture_target: Option<wgpu::Texture>,
    /// Scratch only when opacity groups require patching after packing.
    instances: Vec<Instance>,
    visibility: batches::Visibility,
    /// The alignment slots are padded to; `dynamic_offset` steps by it.
    uniform_align: u32,
    max_buffer_size: u64,
    /// Scratch for dynamic uniforms, fragments first and then sprite draws.
    fragment_bytes: Vec<u8>,
    sprites: sprites::Cache,
    /// The color a frame is cleared to before anything is drawn.
    ///
    /// A runner usually sets it to the theme's background each frame. It
    /// is written straight through: the renderer asks for a non-sRGB
    /// surface, so each component is the byte it lands as, the same way a
    /// quad's color is.
    pub clear_color: wgpu::Color,
    /// A picture drawn over the clear and under everything the frame
    /// draws ([`Renderer::set_ground`]), when there is one.
    ground: Option<Ground>,
    /// The backdrop blur's pipelines (backlog F129): made the first time a
    /// frame blurs, kept for the renderer's life.
    backdrop_pipes: Option<backdrop::Pipes>,
    /// Its offscreen frame, at the surface's size, and its scratch, at the
    /// largest blur's (backlog RG150): made when a frame blurs, dropped by
    /// the first frame that does not.
    backdrop: backdrop::Targets,
    /// The frame's blurs, in paint order.
    blurs: Vec<backdrop::Blur>,
    /// The frame's groups (ADR 0056), inner before outer, each placed in
    /// one of `group_targets`; empty on a frame that draws none.
    groups: Vec<groups::Plan>,
    group_stack: Vec<u32>,
    group_kids: groups::Order,
    group_depths: groups::Order,
    group_targets: groups::Targets,
}

/// The picture under a frame: its texture, the part of it the window
/// shows (`uv`), and the pipeline that draws it across the viewport.
struct Ground {
    pipeline: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    uv: wgpu::Buffer,
    pending_uv: Option<[f32; 4]>,
    /// Kept for the bind group, which holds a view of it.
    _texture: wgpu::Texture,
}

/// What one frame draws from, in one buffer: the globals at offset 0,
/// one parameter slot per fragment from [`FRAGMENTS_AT`], the instances
/// after those; group 0 naming the globals and the atlas, and group 1
/// naming the fragment slots.
///
/// On a device with mapped frames (backlog C53) a renderer keeps a ring of
/// these. A slot is written while it is mapped, unmapped for the submit
/// that draws it and asked to map again right after; the poll or submit
/// that finds the GPU done with it runs the callback and the slot is
/// ready again — the next frame's, on an M3 Pro drawing 10k quads at 120 Hz,
/// so a ring is mostly one slot. Nothing is copied, so a steady frame
/// wakes no blit. Elsewhere there is one slot, written by
/// `write_buffer`.
struct FrameSlot {
    buf: wgpu::Buffer,
    /// How many instances fit, and how many fragment slots.
    cap: usize,
    frag_cap: usize,
    /// Where the instances start: past the fragment slots.
    instances_at: u64,
    bind: wgpu::BindGroup,
    frag_bind: wgpu::BindGroup,
    /// Mapped and not in flight: set by the map callback, cleared at the
    /// unmap.
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Where a frame slot's fragment parameters start: past the globals, at
/// the uniform offset alignment wgpu holds every device to.
const FRAGMENTS_AT: u64 = 256;

/// How many frame slots a ring grows to before a frame waits for one: a
/// frame is in flight for at most the surface's latency (three), and a
/// slot comes back a poll after that.
const MAX_FRAME_SLOTS: usize = 6;

/// What making a frame slot takes from its renderer.
struct SlotKit<'a> {
    device: &'a wgpu::Device,
    mapped: bool,
    layout: &'a wgpu::BindGroupLayout,
    frag_layout: &'a wgpu::BindGroupLayout,
    atlas: &'a wgpu::Texture,
    samplers: &'a Samplers,
    /// The fragment slots' stride: the dynamic-offset alignment.
    align: u32,
}

/// Uniforms and instances share a single buffer. They may each fit
/// separately after rounding up, but exceed the device limit together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SlotSize {
    instances: usize,
    uniforms: usize,
}

impl SlotSize {
    fn fits(self, align: u32, limit: u64) -> bool {
        let uniforms = (self.uniforms as u64).saturating_mul(u64::from(align));
        let instances = (self.instances as u64).saturating_mul(size_of::<Instance>() as u64);
        // Dynamic uniform offsets are u32, even on a larger device.
        uniforms.saturating_sub(u64::from(align)) <= u64::from(u32::MAX)
            && FRAGMENTS_AT
                .saturating_add(uniforms)
                .saturating_add(instances)
                <= limit.min(isize::MAX as u64)
    }

    fn required(
        instances: usize,
        uniforms: usize,
        align: u32,
        limit: u64,
    ) -> Result<Self, RenderError> {
        // Both bindings need storage even if a frame uses neither.
        let size = Self {
            instances: instances.max(1),
            uniforms: uniforms.max(1),
        };
        size.fits(align, limit)
            .then_some(size)
            .ok_or(RenderError::Validation)
    }

    fn grow(self, cap: usize, frag_cap: usize, align: u32, limit: u64) -> Self {
        let rounded = Self {
            instances: cap.max(self.instances.next_power_of_two()),
            uniforms: frag_cap.max(self.uniforms.next_power_of_two()),
        };
        if rounded.fits(align, limit) {
            rounded
        } else {
            self
        }
    }
}

impl FrameSlot {
    /// A slot for `cap` instances and `frag_cap` fragments: mapped and
    /// ready on a mapped device, copied into elsewhere.
    fn new(kit: &SlotKit<'_>, size: SlotSize) -> Self {
        let SlotSize {
            instances: cap,
            uniforms: frag_cap,
        } = size;
        let instances_at = FRAGMENTS_AT + (frag_cap * kit.align as usize) as u64;
        let buf = kit.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kui.frame"),
            size: instances_at + (cap * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::UNIFORM
                | if kit.mapped {
                    wgpu::BufferUsages::MAP_WRITE
                } else {
                    wgpu::BufferUsages::COPY_DST
                },
            mapped_at_creation: kit.mapped,
        });
        let atlas = kit.atlas.create_view(&Default::default());
        let bind = create_bind_group(
            kit.device,
            kit.layout,
            &globals_binding(&buf),
            &atlas,
            kit.samplers,
        );
        let frag_bind = create_fragment_bind_group(kit.device, kit.frag_layout, &buf);
        Self {
            buf,
            cap,
            frag_cap,
            instances_at,
            bind,
            frag_bind,
            ready: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(kit.mapped)),
        }
    }

    fn ready(&self) -> bool {
        self.ready.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// A frame slot's globals, as group 0's binding 0 takes them.
fn globals_binding(buf: &wgpu::Buffer) -> wgpu::BufferBinding<'_> {
    wgpu::BufferBinding {
        buffer: buf,
        offset: 0,
        size: std::num::NonZeroU64::new(std::mem::size_of::<Globals>() as u64),
    }
}

use kui_core::gpu::GROUND_SHADER;

struct Samplers {
    linear: wgpu::Sampler,
    nearest: wgpu::Sampler,
}

#[cfg(test)]
#[derive(Default, Debug)]
struct ImageWork {
    map_locks: usize,
    writes: usize,
    uploads: usize,
    prepare: std::time::Duration,
}

struct TextureBind {
    // A fixed image draw ignores time. Remember the last value actually
    // uploaded in case the same texture is used by a shader again later.
    clock: f32,
    prepared: (u64, u32),
    frame_index: usize,
    texture: std::sync::Arc<ImageTexture>,
    globals: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

// Atlas draws use the frame globals. Only a custom shader sampling a
// standalone texture needs a clock in that texture's private bind group.
fn clocked_textures(dl: &DisplayList) -> std::collections::HashSet<u64> {
    let mut ids = std::collections::HashSet::new();
    let mut include = |image| {
        if let kui_core::FragmentImage::Texture { index, .. } = image
            && let Some(texture) = dl.textures.get(index as usize)
        {
            ids.insert(texture.id.to_ffi());
        }
    };
    for draw in &dl.fragments {
        include(draw.image);
    }
    for sprite in &dl.sprite_draws {
        if !sprite.draw.shader.is_identity() {
            include(sprite.image);
        }
    }
    ids
}

fn upload_image(gpu: &Gpu, texture: &wgpu::Texture, px: &kui_core::display::TexturePixels) {
    #[cfg(test)]
    gpu.0
        .image_uploads
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    gpu.queue().write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &px.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(px.width * 4),
            rows_per_image: Some(px.height),
        },
        wgpu::Extent3d {
            width: px.width,
            height: px.height,
            depth_or_array_layers: 1,
        },
    );
}

/// The alpha mode an opaque window presents with: `Opaque` wherever the
/// surface offers it — every surface a window gets does — and the
/// surface's first mode otherwise. The first mode was the choice before
/// a surface could be transparent, and is `Opaque` everywhere but a
/// D3D12 composition swapchain, which lists `Auto` first.
fn opaque_mode(modes: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    if modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Opaque)
    }
}

/// The alpha mode a transparent window presents with, of the ones the
/// surface offers, or `None` when it offers none that composites the
/// frame kui draws — which is premultiplied. `PreMultiplied` first; on
/// Metal, `PostMultiplied`, which is only how wgpu names a layer that is
/// not opaque, and Core Animation composites a layer's pixels as
/// premultiplied whatever it is called; then `Inherit`, the window
/// system's own way, which under Wayland and an ARGB X11 visual is
/// premultiplied too. Never `PostMultiplied` on Vulkan or D3D12, where it
/// means straight alpha and every translucent pixel would darken.
fn transparent_mode(
    modes: &[wgpu::CompositeAlphaMode],
    backend: wgpu::Backend,
) -> Option<wgpu::CompositeAlphaMode> {
    use wgpu::CompositeAlphaMode as M;
    let mut wanted = vec![M::PreMultiplied];
    if backend == wgpu::Backend::Metal {
        wanted.push(M::PostMultiplied);
    }
    wanted.push(M::Inherit);
    wanted.into_iter().find(|m| modes.contains(m))
}

/// How many frames may be queued ahead of the one on screen by default: two, or one on Windows.
///
/// With two, a drawable to render into is waiting while the previous
/// frame's is still out, so a frame whose thread woke a little late still
/// makes its vsync (on Metal this is triple buffering). The price is that
/// a frame built the moment a drawable frees reaches the screen a vsync
/// later than it could; `kui-native` wins that back by starting frames at
/// the display's vsync, and a runner driven any other way pays it. On
/// Windows the flip-model swapchain delivers every vsync with a single
/// queued frame, so the second would be latency for nothing. Change it
/// per renderer with [`Renderer::set_frame_latency`].
pub const DEFAULT_FRAME_LATENCY: u32 = if cfg!(target_os = "windows") { 1 } else { 2 };

impl Renderer {
    /// A renderer for one window, on a device of its own.
    ///
    /// `width` and `height` are the window's size in physical pixels.
    /// Fails when no adapter can present to `target` or the surface cannot
    /// be configured. Use [`Renderer::new_in`] for every window after the
    /// first, so they share the device.
    pub async fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::new_with(target, width, height, GpuOptions::default()).await
    }

    /// [`Renderer::new`] on a device opened with `options` — what every
    /// window on it must be able to do ([`GpuOptions`]) — and, under
    /// [`GpuOptions::transparent`], this window's surface presented with
    /// alpha where it can be ([`Renderer::transparent`]).
    pub async fn new_with(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
        options: GpuOptions,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::open_window(
            target.into(),
            width,
            height,
            options,
            Gpu::instance_descriptor(options),
        )
        .await
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn runner_instance(options: GpuOptions) -> (wgpu::InstanceDescriptor, DevicePolicy) {
        let mut desc = Gpu::instance_descriptor(options);
        if std::env::var_os("WGPU_VALIDATION_INDIRECT_CALL").is_none() {
            Self::direct_draws_only(&mut desc);
        }
        #[cfg(target_os = "macos")]
        let policy = DevicePolicy::default();
        #[cfg(windows)]
        let policy = {
            use wgpu::Dx12UseFrameLatencyWaitableObject as Wait;
            // All windows on the instance must use the same wait policy.
            let runner_waits = desc.backends.contains(wgpu::Backends::DX12)
                && matches!(
                    desc.backend_options.dx12.latency_waitable_object,
                    Wait::Wait
                )
                && !std::env::var("KUI_FRAME_PACING").is_ok_and(|s| s.trim() == "0");
            if runner_waits {
                desc.backend_options.dx12.latency_waitable_object = Wait::DontWait;
            }
            DevicePolicy {
                runner_waits,
                private_dx12: true,
            }
        };
        (desc, policy)
    }

    /// Prepare the private D3D12 device while the runner starts up.
    ///
    /// # Safety
    /// The same restrictions as [`Self::new_for_native_runner`] apply.
    #[cfg(windows)]
    #[doc(hidden)]
    pub unsafe fn prepare_native_gpu(options: GpuOptions) -> Option<Gpu> {
        let (desc, policy) = Self::runner_instance(options);
        if desc.backends != wgpu::Backends::DX12 {
            return None;
        }
        report_faults();
        pollster::block_on(Gpu::open(wgpu::Instance::new(desc), None, options, policy)).ok()
    }

    /// The private native runner never records indirect draws or dispatches.
    /// Skip building wgpu's otherwise unused indirect-validation pipelines.
    ///
    /// # Safety
    /// Only use the resulting device inside the runner. No indirect command
    /// may be encoded on it, including through a clone or a second window.
    /// Never expose this renderer, device or queue to application code.
    #[cfg(any(windows, target_os = "macos"))]
    #[doc(hidden)]
    pub async unsafe fn new_for_native_runner(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
        options: GpuOptions,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        report_faults();
        let (desc, policy) = Self::runner_instance(options);
        let (gpu, surface) =
            Gpu::open_surface(wgpu::Instance::new(desc), target.into(), options, policy).await?;
        Self::for_surface(gpu, surface, width, height, options.transparent).await
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn direct_draws_only(desc: &mut wgpu::InstanceDescriptor) {
        #[cfg(windows)]
        let backend = wgpu::Backends::DX12;
        #[cfg(target_os = "macos")]
        let backend = wgpu::Backends::METAL;
        // Preserve validation runs and any alternate backend configuration.
        if !desc
            .flags
            .intersects(wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::GPU_BASED_VALIDATION)
            && desc
                .backends
                .intersection(wgpu::Instance::enabled_backend_features())
                == backend
        {
            desc.flags
                .remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        }
    }

    async fn open_window(
        target: wgpu::SurfaceTarget<'static>,
        width: u32,
        height: u32,
        options: GpuOptions,
        desc: wgpu::InstanceDescriptor,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Gpu::with_surface(target, options, desc, |gpu, surface| {
            Self::for_surface(gpu, surface, width, height, options.transparent)
        })
        .await
    }

    async fn for_surface(
        gpu: Gpu,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let config = Self::surface_config(&gpu, &surface, width, height, transparent)?;
        if let Some(err) = Self::configure_surface(&gpu, &surface, &config).await {
            return Err(format!("configuring the surface: {err}").into());
        }
        #[cfg(target_os = "android")]
        let internal = gpu.device().push_error_scope(wgpu::ErrorFilter::Internal);
        #[cfg(any(target_arch = "wasm32", target_os = "android"))]
        let validation = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        let renderer = Self::assemble(gpu, Some(surface), config);
        #[cfg(any(target_arch = "wasm32", target_os = "android"))]
        let error = validation.pop().await;
        #[cfg(target_os = "android")]
        let error = error.or(internal.pop().await);
        #[cfg(any(target_arch = "wasm32", target_os = "android"))]
        if let Some(err) = error {
            return Err(format!("creating renderer resources: {err}").into());
        }
        Ok(renderer)
    }

    /// Whether the surface is presented with alpha, so what is behind the
    /// window shows where a frame paints nothing and through a colour with
    /// alpha ([`Renderer::new_with`], [`Renderer::new_in_with`]). The frame
    /// is premultiplied, which is what every quad and glyph already blends
    /// to; clear it to a transparent [`Renderer::clear_color`] for the
    /// window to show through.
    pub fn transparent(&self) -> bool {
        !matches!(
            self.config.alpha_mode,
            wgpu::CompositeAlphaMode::Opaque | wgpu::CompositeAlphaMode::Auto
        )
    }

    /// A renderer for another window on an existing device, the one every
    /// window of the app shares. Get `gpu` from the first renderer's
    /// [`Renderer::gpu`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new_in(
        gpu: &Gpu,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::new_in_with(gpu, target, width, height, false)
    }

    /// [`Renderer::new_in`] for a window whose surface is presented with
    /// alpha (`transparent`, backlog F126). Decided here, once, and not by
    /// a reconfigure: a D3D12 swapchain keeps the alpha mode it was made
    /// with, and resizing it later changes nothing — measured on Windows
    /// 11, where a surface reconfigured to premultiplied after it was made
    /// opaque went on compositing over black. Where the surface cannot
    /// take alpha — a D3D12 device not opened with
    /// [`GpuOptions::transparent`], a Vulkan or GL surface that offers
    /// only opaque — it is opaque, and [`Renderer::transparent`] says so.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new_in_with(
        gpu: &Gpu,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let surface = gpu.create_surface(target)?;
        let config = Self::surface_config(gpu, &surface, width, height, transparent)?;
        if let Some(err) = pollster::block_on(Self::configure_surface(gpu, &surface, &config)) {
            return Err(format!("configuring the surface: {err}").into());
        }
        Ok(Self::assemble(gpu.clone(), Some(surface), config))
    }

    /// Labels subsequent GPU command buffers with the host window and frame
    /// sequence, so CPU input samples can be matched to physical presentations.
    pub fn label_frame(&mut self, window: u64, frame: u64) {
        self.frame_label = Some((window, frame));
    }

    fn frame_label<'a>(&self, storage: &'a mut [u8; 64]) -> Option<&'a str> {
        self.frame_label
            .map(|(window, frame)| format_label(storage, window, frame))
    }

    /// The device this renderer draws with, to open another window on.
    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// Sets how many frames may be queued ahead of the one on screen (at
    /// least one; see [`DEFAULT_FRAME_LATENCY`]). Reconfigures the surface
    /// when the value changes.
    pub fn set_frame_latency(&mut self, frames: u32) {
        let frames = frames.max(1);
        if self.config.desired_maximum_frame_latency != frames {
            self.config.desired_maximum_frame_latency = frames;
            if let Some(s) = &self.surface {
                s.configure(self.gpu.device(), &self.config);
            }
        }
    }

    /// The frame latency the surface is configured with.
    pub fn frame_latency(&self) -> u32 {
        self.config.desired_maximum_frame_latency
    }

    fn surface_config(
        gpu: &Gpu,
        surface: &wgpu::Surface<'static>,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<wgpu::SurfaceConfiguration, Box<dyn std::error::Error>> {
        let device = gpu.device();
        let caps = surface.get_capabilities(gpu.adapter());
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f == f.remove_srgb_suffix())
            .or_else(|| caps.formats.first().copied())
            .ok_or("no compatible surface format")?;
        let backend = gpu.adapter().get_info().backend;
        // Not on a device whose surfaces cannot show what is behind the
        // window (Windows, unless `see_through_by_visual`): there a mode
        // with alpha would composite over black and still say transparent.
        let alpha_mode = (transparent && gpu.0.alpha)
            .then(|| transparent_mode(&caps.alpha_modes, backend))
            .flatten()
            .unwrap_or_else(|| opaque_mode(&caps.alpha_modes));
        Ok(wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.clamp(1, device.limits().max_texture_dimension_2d),
            height: height.clamp(1, device.limits().max_texture_dimension_2d),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode,
            color_space: wgpu::SurfaceColorSpace::Auto,
            view_formats: vec![],
            // See `DEFAULT_FRAME_LATENCY`; a runner that wants another
            // says so through `set_frame_latency`.
            desired_maximum_frame_latency: DEFAULT_FRAME_LATENCY,
        })
    }

    async fn configure_surface(
        gpu: &Gpu,
        surface: &wgpu::Surface<'static>,
        config: &wgpu::SurfaceConfiguration,
    ) -> Option<wgpu::Error> {
        // A configure that fails only reports to the device's error
        // handler, and the first acquire on the unconfigured surface is a
        // panic inside wgpu; caught here, it is this constructor's error
        // — a window DXGI will not give a second swapchain, say.
        let device = gpu.device();
        #[cfg(target_os = "android")]
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(device, config);
        let error = scope.pop().await;
        #[cfg(target_os = "android")]
        let error = error.or(internal.pop().await);
        error
    }

    /// A renderer with no window: it draws into textures it is handed
    /// ([`Renderer::render_to`]) and reads frames back
    /// ([`Renderer::capture`]), never presents (backlog C55). For a host
    /// that composites kui with content of its own on its own device — a
    /// game engine, a 3D panel — and for pixels with no window at all,
    /// on a device from [`Gpu::windowless`].
    ///
    /// `format` is what every target must be: a non-sRGB one, as a
    /// window's surface is, so a colour lands as the byte it names;
    /// [`Renderer::capture`] reads `Rgba8Unorm` and `Bgra8Unorm`. Fails
    /// for a format the device cannot render to and blend.
    pub fn windowless(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let caps = gpu.adapter().get_texture_format_features(format);
        if !caps
            .allowed_usages
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
            || !caps
                .flags
                .contains(wgpu::TextureFormatFeatureFlags::BLENDABLE)
        {
            return Err(
                format!("{format:?} is not a format this device renders to and blends").into(),
            );
        }
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: 1,
            height: 1,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            color_space: wgpu::SurfaceColorSpace::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: DEFAULT_FRAME_LATENCY,
        };
        Ok(Self::assemble(gpu.clone(), None, config))
    }

    /// A direct Metal window defers wgpu's stock shader, atlas and frame
    /// slots until the first fallback or capture.
    fn assemble(
        gpu: Gpu,
        surface: Option<wgpu::Surface<'static>>,
        config: wgpu::SurfaceConfiguration,
    ) -> Self {
        let device = gpu.device();
        let dual_source = gpu.dual_source();
        // Dual source: the shader outputs premultiplied color and a
        // per-channel coverage; out = src + dst * (1 - coverage). For
        // ordinary quads every channel's coverage equals alpha, which is
        // exactly premultiplied alpha blending.
        let blend = if dual_source {
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrc1,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrc1Alpha,
                    operation: wgpu::BlendOperation::Add,
                },
            }
        } else {
            wgpu::BlendState::ALPHA_BLENDING
        };

        let specialization = std::env::var("KUI_SPECIALIZE");
        let specialize = specialization.as_deref() == Ok("1")
            || (gpu.adapter().get_info().backend == wgpu::Backend::Metal
                && specialization.as_deref() != Ok("0"));
        let atlas_size = kui_core::atlas::ATLAS_SIZE;
        // The *device's* limit, not the adapter's: the device is opened with
        // `Limits::default()`, whose `min_uniform_buffer_offset_alignment` is
        // 256, and validation holds a dynamic offset to what the device asked
        // for rather than to what the hardware could have done. An adapter
        // reporting the smaller 64 — which DX12 does — then gave 64-byte slots
        // and a validation error on the frame's second fragment.
        let limits = device.limits();
        let uniform_align = limits
            .min_uniform_buffer_offset_alignment
            .max(sprites::UNIFORM_SIZE as u32);
        let mut renderer = Self {
            #[cfg(windows)]
            frame_ready: false,
            #[cfg(target_os = "macos")]
            metal_encoder: if surface.is_some()
                && gpu.0.owned_metal
                && gpu.0.mapped_frames
                && std::env::var("KUI_NATIVE_METAL").as_deref() != Ok("0")
            {
                metal::encoder(&gpu)
            } else {
                None
            },
            gpu,
            surface,
            config,
            frame_label: None,
            bindings: LazyBindings::default(),
            blend,
            specialize,
            quads: std::sync::OnceLock::new(),
            slots: Vec::new(),
            slot: 0,
            recording: None,
            texture_binds: Default::default(),
            texture_epoch: 0,
            image_frame: 0,
            image_globals: Globals::default(),
            image_globals_since: 1,
            #[cfg(test)]
            image_work: ImageWork::default(),
            atlas_tex: None,
            atlas_size,
            atlas_epoch: u64::MAX,
            atlas_rev: 0,
            atlas_id: 0,
            #[cfg(not(target_arch = "wasm32"))]
            capture_target: None,
            instances: Vec::new(),
            visibility: batches::Visibility::default(),
            uniform_align,
            max_buffer_size: limits.max_buffer_size,
            fragment_bytes: Vec::new(),
            sprites: Default::default(),
            clear_color: wgpu::Color {
                r: 0.06,
                g: 0.065,
                b: 0.08,
                a: 1.0,
            },
            ground: None,
            backdrop_pipes: None,
            backdrop: backdrop::Targets::default(),
            groups: Vec::new(),
            group_stack: Vec::new(),
            group_kids: groups::Order::default(),
            group_depths: groups::Order::default(),
            group_targets: groups::Targets::default(),
            blurs: Vec::new(),
        };
        // The wgpu paths upload to their atlas before drawing. A direct
        // submission has its own texture and never needs this mirror.
        #[cfg(target_os = "macos")]
        if renderer.metal_encoder.is_some() {
            return renderer;
        }
        renderer.ensure_atlas_size(atlas_size);
        renderer.quad_pipelines();
        renderer
    }

    fn quad_pipelines(&self) -> &QuadPipelines {
        self.quads.get_or_init(|| {
            let bindings = self.bindings.get(&self.gpu);
            let build = |kind| {
                quad_pipeline(
                    self.gpu.device(),
                    &bindings.quad_layout,
                    bindings.fragment_layouts.vertex(&self.gpu),
                    self.config.format,
                    self.blend,
                    kind,
                )
            };
            #[cfg(target_os = "macos")]
            if self.specialize && self.gpu.0.owned_metal {
                let (general, specialized) = metal::compile_pipelines(build);
                return QuadPipelines {
                    general,
                    specialized,
                };
            }
            QuadPipelines {
                general: build(-1),
                specialized: self.specialize.then(|| [build(0), build(1)]),
            }
        })
    }

    /// Draws `rgba` (`width` by `height` pixels, four bytes each, row by
    /// row from the top left, the bytes the surface takes as they are) over
    /// the clear and under everything a frame draws, opaque, stretched
    /// across the viewport and sampled with linear filtering — so a small
    /// picture reads as a soft one. What a runner draws as a window's
    /// ground where the OS has no material to put behind it: the
    /// wallpaper, scaled down and blurred once (backlog F126). Which part
    /// of the picture shows is [`Renderer::set_ground_uv`]; all of it
    /// until that is called. A degenerate size, or pixels that are not
    /// that size, clear it.
    pub fn set_ground(&mut self, rgba: &[u8], width: u32, height: u32) {
        let max = self.gpu.device().limits().max_texture_dimension_2d;
        if width == 0
            || height == 0
            || width > max
            || height > max
            || rgba.len() != width as usize * height as usize * 4
        {
            self.ground = None;
            return;
        }
        let device = self.gpu.device();
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("kui.ground"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        let uv = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kui.ground.uv"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.gpu
            .queue()
            .write_buffer(&uv, 0, bytemuck::cast_slice(&[0.0f32, 0.0, 1.0, 1.0]));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kui.ground"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kui.ground"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uv.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(
                        &self.bindings.get(&self.gpu).samplers.linear,
                    ),
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kui.ground"),
            source: wgpu::ShaderSource::Wgsl(GROUND_SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("kui.ground"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("kui.ground"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.config.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.ground = Some(Ground {
            pipeline,
            bind,
            uv,
            pending_uv: None,
            _texture: texture,
        });
    }

    /// Which part of the ground shows across the viewport: `[u0, v0, u1,
    /// v1]` in the picture's own 0..1 coordinates, the top-left corner
    /// first. Outside 0..1 the picture's edge is stretched. Nothing without
    /// a ground.
    pub fn set_ground_uv(&mut self, uv: [f32; 4]) {
        if let Some(g) = &mut self.ground {
            g.pending_uv = Some(uv);
        }
    }

    /// Takes the ground away ([`Renderer::set_ground`]).
    pub fn clear_ground(&mut self) {
        self.ground = None;
    }

    /// Whether a ground is drawn under the frame.
    pub fn has_ground(&self) -> bool {
        self.ground.is_some()
    }

    /// Whether this device can draw LCD subpixel glyphs
    /// (`QuadKind::GlyphSubpixel`) as intended.
    ///
    /// Pass it to `Core::set_subpixel_text` once after opening the
    /// renderer; when it is `false` the core keeps rasterizing grayscale
    /// masks, which every device blends correctly.
    pub fn subpixel_text(&self) -> bool {
        self.gpu.dual_source()
    }

    /// Reconfigures the swapchain for a new window size, in physical pixels.
    ///
    /// The size is clamped to at least 1 (a minimized window reports zero,
    /// and a zero-sized surface is a validation error) and to the device's
    /// largest texture (Windows hands out nonsense sizes mid-resize, and
    /// configuring past the limit panics inside wgpu). A clamped frame is
    /// one wrong picture; the next real size fixes it.
    pub fn resize(&mut self, width: u32, height: u32) {
        let max = self.gpu.device().limits().max_texture_dimension_2d;
        self.config.width = width.clamp(1, max);
        self.config.height = height.clamp(1, max);
        if let Some(s) = &self.surface {
            s.configure(self.gpu.device(), &self.config);
        }
    }

    /// The format every target this renderer draws into must be: the
    /// surface's, or the one [`Renderer::windowless`] was given.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Uploads the atlas page when it changed since this renderer last
    /// did: by its `dirty` flag for the renderer that `owns` it (the
    /// core's, which clears the flag after), and by its `rev` for one that
    /// does not and must leave the flag alone, a capture's. Leaves `dirty`
    /// to the caller.
    fn sync_atlas(&mut self, atlas: &GlyphAtlas, owns: bool) {
        // Consuming the dirty rect here invalidates the independent Metal
        // mirror. A subsequent native draw must start with the whole page.
        #[cfg(target_os = "macos")]
        if owns
            && atlas.dirty
            && let Some(native) = &mut self.metal_encoder
        {
            native.reset();
        }
        self.ensure_atlas_size(atlas.size);
        let changed = if owns {
            atlas.dirty
        } else {
            atlas.id() != self.atlas_id || atlas.rev != self.atlas_rev
        };
        let same_page = self.atlas_epoch == atlas.epoch && self.atlas_id == atlas.id();
        if changed || !same_page {
            // The core's own renderer, on the page it uploaded last, sends
            // only what changed since (backlog F228): a new glyph is its
            // rect, not the 4 MB page. Rows are the page's, so the rect is
            // read in place.
            let [x, y, w, h] = match atlas.dirty_rect() {
                Some(rect) if owns && same_page => rect,
                _ => [0, 0, atlas.size, atlas.size],
            };
            self.write_atlas_rect(
                [x, y, w, h],
                &atlas.pixels,
                (u64::from(y) * u64::from(atlas.size) + u64::from(x)) * 4,
                atlas.size * 4,
            );
            self.atlas_epoch = atlas.epoch;
            self.atlas_rev = atlas.rev;
            self.atlas_id = atlas.id();
        }
    }

    fn ensure_atlas_size(&mut self, size: u32) {
        if size == self.atlas_size && self.atlas_tex.is_some() {
            return;
        }
        self.atlas_size = size;
        let atlas = self
            .atlas_tex
            .insert(create_atlas_texture(self.gpu.device(), size));
        self.atlas_epoch = u64::MAX;
        if self.slots.is_empty() {
            return;
        }
        let view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
        let bindings = self.bindings.get(&self.gpu);
        for slot in &mut self.slots {
            slot.bind = create_bind_group(
                self.gpu.device(),
                &bindings.bind_layout,
                &globals_binding(&slot.buf),
                &view,
                &bindings.samplers,
            );
        }
    }

    fn write_atlas_rect(&self, [x, y, w, h]: [u32; 4], rgba: &[u8], offset: u64, stride: u32) {
        self.gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self
                    .atlas_tex
                    .as_ref()
                    .expect("atlas initialized for upload"),
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset,
                bytes_per_row: Some(stride),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Mirrors a tightly packed atlas update from a separate Wasm instance.
    #[cfg(target_arch = "wasm32")]
    pub fn upload_atlas_region(
        &mut self,
        size: u32,
        rect @ [x, y, w, h]: [u32; 4],
        rgba: &[u8],
    ) -> Result<(), RenderError> {
        self.check_frame()?;
        if w == 0
            || h == 0
            || size > self.gpu.device().limits().max_texture_dimension_2d
            || w > size
            || h > size
            || x > size - w
            || y > size - h
            || rgba.len() as u64 != u64::from(w) * u64::from(h) * 4
        {
            return Err(RenderError::Validation);
        }
        self.ensure_atlas_size(size);
        self.write_atlas_rect(rect, rgba, 0, w * 4);
        Ok(())
    }

    /// Puts the frame's instances, fragment parameters (`fragment_bytes`)
    /// and `globals` where its draw reads them.
    ///
    /// On a device with mapped frames: picks a ready slot from the ring —
    /// polling once when none is, adding one while the ring is short,
    /// waiting on the GPU when it is full — grows it if the frame does not
    /// fit, and writes into its mapping; [`Renderer::render`] unmaps it
    /// just before the submit, so a frame that never submits leaves it
    /// ready. Elsewhere: `write_buffer` into the one slot.
    fn write_frame(&mut self, dl: &DisplayList, globals: &Globals, required: SlotSize) {
        let need = self.visibility.len(dl);
        let byte_len = need * std::mem::size_of::<Instance>();
        let write = |mut dst: wgpu::WriteOnly<'_, [u8]>| {
            if self.instances.is_empty() {
                self.visibility.write(dl, dst);
            } else {
                dst.copy_from_slice(bytemuck::cast_slice(&self.instances));
            }
        };
        let frags = self.fragment_bytes.len() / self.uniform_align as usize;
        let bindings = self.bindings.get(&self.gpu);
        let kit = SlotKit {
            device: self.gpu.device(),
            mapped: self.gpu.0.mapped_frames,
            layout: &bindings.bind_layout,
            frag_layout: &bindings.fragment_bind_layout,
            atlas: self
                .atlas_tex
                .as_ref()
                .expect("atlas initialized before drawing"),
            samplers: &bindings.samplers,
            align: self.uniform_align,
        };
        let allocate = |cap, frag_cap| {
            FrameSlot::new(
                &kit,
                required.grow(cap, frag_cap, kit.align, self.max_buffer_size),
            )
        };
        if self.slots.is_empty() {
            let minimum = if kit.mapped { 1024 } else { 4096 };
            self.slots.push(allocate(minimum, 16));
        }
        let grown = |slot: &FrameSlot| allocate(slot.cap, slot.frag_cap);
        if !kit.mapped {
            let slot = &mut self.slots[0];
            if need > slot.cap || frags > slot.frag_cap {
                *slot = grown(slot);
            }
            let queue = self.gpu.queue();
            if let Some(size) = wgpu::BufferSize::new(byte_len as u64) {
                if !self.instances.is_empty() {
                    queue.write_buffer(
                        &slot.buf,
                        slot.instances_at,
                        bytemuck::cast_slice(&self.instances),
                    );
                } else if let Some(mut dst) =
                    queue.write_buffer_with(&slot.buf, slot.instances_at, size)
                {
                    write(dst.slice(..));
                } else {
                    // A backend may decline staging. Preserve the ordinary upload.
                    let packed: Vec<_> = self
                        .visibility
                        .quads(dl)
                        .map(|q| instance_of(q, &dl.clips, &dl.textures))
                        .collect();
                    queue.write_buffer(&slot.buf, slot.instances_at, bytemuck::cast_slice(&packed));
                }
            }
            if frags > 0 {
                queue.write_buffer(&slot.buf, FRAGMENTS_AT, &self.fragment_bytes);
            }
            queue.write_buffer(&slot.buf, 0, bytemuck::bytes_of(globals));
            return;
        }
        let find = |slots: &[FrameSlot], from: usize| {
            (0..slots.len())
                .map(|i| (from + i) % slots.len())
                .find(|&i| slots[i].ready())
        };
        let from = (self.slot + 1) % self.slots.len();
        let mut found = find(&self.slots, from);
        if found.is_none() {
            let _ = kit.device.poll(wgpu::PollType::Poll);
            found = find(&self.slots, from);
        }
        if found.is_none() && self.slots.len() >= MAX_FRAME_SLOTS {
            let _ = kit.device.poll(wgpu::PollType::wait_indefinitely());
            found = find(&self.slots, from);
        }
        let i = found.unwrap_or_else(|| {
            // As large as the largest in the ring, so a new one does not
            // grow again a frame later.
            let largest = self
                .slots
                .iter()
                .max_by_key(|s| s.cap)
                .expect("a ring is never empty");
            self.slots.push(grown(largest));
            self.slots.len() - 1
        });
        self.slot = i;
        let slot = &mut self.slots[i];
        if need > slot.cap || frags > slot.frag_cap {
            // The old buffer goes mapped and unused; dropping it is all
            // it needs.
            *slot = grown(slot);
        }
        let mut view = match slot.buf.get_mapped_range_mut(..) {
            Ok(view) => view,
            // Not mapped after all (a device going away refuses maps):
            // a new one is, from creation.
            Err(_) => {
                *slot = grown(slot);
                slot.buf
                    .get_mapped_range_mut(..)
                    .expect("a buffer mapped at creation is mapped")
            }
        };
        view.slice(..std::mem::size_of::<Globals>())
            .copy_from_slice(bytemuck::bytes_of(globals));
        let at = FRAGMENTS_AT as usize;
        view.slice(at..at + self.fragment_bytes.len())
            .copy_from_slice(&self.fragment_bytes);
        let at = slot.instances_at as usize;
        write(view.slice(at..at + byte_len));
    }

    /// Plans the frame's backdrop blurs (backlog F129), and makes or drops
    /// what drawing them takes: the pipelines once, the offscreen frame at
    /// the surface's size, the scratch at what the largest blur needs, a
    /// parameter slot per blur. An absent extent skips the scan when
    /// there are no backdrop quads or the host cannot supply pixels.
    ///
    /// A frame without a blur drops the frame and the scratch there and
    /// then (backlog RG150; [`backdrop::Targets::fit`] says why).
    fn plan_backdrops(&mut self, dl: &DisplayList, extent: Option<(u32, u32)>) {
        self.blurs.clear();
        let Some((w, h)) = extent else {
            self.backdrop = backdrop::Targets::default();
            return;
        };
        for (i, q) in dl.quads.iter().enumerate() {
            if q.kind == QuadKind::Backdrop
                && let Some(b) = backdrop::plan(i as u32, q, dl.clip_of(q), w, h)
            {
                self.blurs.push(b);
            }
        }
        if self.blurs.is_empty() {
            self.backdrop = backdrop::Targets::default();
            return;
        }
        let device = self.gpu.device();
        let align = self.uniform_align;
        let format = self.config.format;
        let pipes = self
            .backdrop_pipes
            .get_or_insert_with(|| backdrop::Pipes::new(device, format, align));
        if self.blurs.len() > pipes.params_cap {
            pipes.params_cap = self.blurs.len().next_power_of_two();
            pipes.params = backdrop::params_buffer(device, pipes.params_cap, align);
            // Every bind group names the old buffer.
            self.backdrop = backdrop::Targets::default();
        }
        self.backdrop
            .fit(device, pipes, format, (w, h), &self.blurs);
        let Some((_, scratch)) = self.backdrop.get() else {
            return;
        };
        let slot = align as usize;
        // These bytes are uploaded before fragment parameter packing.
        let bytes = &mut self.fragment_bytes;
        bytes.clear();
        bytes.resize(self.blurs.len() * slot, 0);
        for (i, b) in self.blurs.iter().enumerate() {
            bytes[i * slot..i * slot + std::mem::size_of::<backdrop::Params>()]
                .copy_from_slice(bytemuck::bytes_of(&scratch.params(b)));
        }
        self.gpu.queue().write_buffer(&pipes.params, 0, bytes);
    }

    /// Plans the frame's groups (ADR 0056): each placed in one of the two
    /// textures, its picture's place written into its end marker's
    /// instance, the textures fitted, and LCD coverage marked for drawing
    /// onto a transparent picture. `any` is
    /// whether the list has a begin marker, noticed during visibility
    /// planning, so a frame without one drops the textures immediately.
    ///
    /// Groups too many for a texture the device can make are drawn as
    /// they would be with groups off: each one's fade folded into the
    /// instances of its run.
    fn plan_groups(&mut self, dl: &DisplayList, any: bool) {
        self.groups.clear();
        if !any {
            self.group_targets.clear();
            return;
        }
        groups::plan(&dl.quads, &mut self.groups, &mut self.group_stack);
        let device = self.gpu.device();
        let max = device.limits().max_texture_dimension_2d;
        let width = dl.viewport.w.ceil() as u32;
        let Some(sizes) = groups::pack(&mut self.groups, width, max) else {
            fold_groups(&dl.quads, &mut self.instances);
            self.groups.clear();
            self.group_targets.clear();
            return;
        };
        self.group_targets
            .fit(device, self.config.format, sizes, max);
        for p in &self.groups {
            let at = p.offset();
            self.instances[p.end as usize].uv = [at[0], at[1], 0.0, 0.0];
            if p.parent == groups::FRAME && self.gpu.dual_source() {
                // Top-level ranges are disjoint and include all nested pictures.
                // LCD glyphs need a single coverage inside these RGBA targets.
                for instance in &mut self.instances[p.begin as usize + 1..p.end as usize] {
                    instance.params[3] = 1.0;
                }
            }
        }
        let n = self.groups.len();
        self.group_kids
            .build(&self.groups, n + 1, |p| (p.parent as usize).min(n));
        let levels = self
            .groups
            .iter()
            .map(|p| p.depth as usize + 1)
            .max()
            .unwrap_or(0);
        self.group_depths
            .build(&self.groups, levels, |p| p.depth as usize);
    }

    fn group_kids(&self, parent: u32) -> &[u32] {
        if self.groups.is_empty() {
            return &[];
        }
        // FRAME follows the last group.
        self.group_kids
            .get((parent as usize).min(self.groups.len()))
    }

    /// Draws `range` into `pass` as [`Self::draw_quads`] does, except that
    /// each group of `parent`'s inside it is its picture, drawn at its end
    /// marker in place of its run.
    fn draw_span(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        dl: &DisplayList,
        range: std::ops::Range<u32>,
        parent: u32,
        prep: &Prepared,
        pictures: &[Option<wgpu::BindGroup>; 2],
    ) {
        let mut at = range.start;
        let children = self.group_kids(parent);
        let first = children.partition_point(|&k| self.groups[k as usize].begin < range.start);
        for &k in &children[first..] {
            let g = &self.groups[k as usize];
            if g.end >= range.end {
                break;
            }
            if at < g.begin {
                self.draw_primitives(pass, dl, at..g.begin, parent, prep);
            }
            if let Some(bind) = &pictures[g.tex()] {
                pass.set_pipeline(&self.quad_pipelines().general);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..6, g.end..g.end + 1);
            }
            at = g.end + 1;
        }
        if at < range.end {
            self.draw_primitives(pass, dl, at..range.end, parent, prep);
        }
    }

    fn draw_primitives(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        dl: &DisplayList,
        range: std::ops::Range<u32>,
        parent: u32,
        prep: &Prepared,
    ) {
        let mut at = range.start;
        if parent == groups::FRAME {
            let first = prep.outlines.partition_point(|p| p.quad < range.start);
            for plan in prep.outlines[first..]
                .iter()
                .take_while(|p| p.quad < range.end)
            {
                self.draw_quads(pass, dl, at..plan.quad, prep);
                for &[x, y, w, h] in &plan.pieces {
                    if w == 0 || h == 0 {
                        continue;
                    }
                    pass.set_scissor_rect(x, y, w, h);
                    self.draw_quads(pass, dl, plan.quad..plan.quad + 1, prep);
                }
                pass.set_scissor_rect(
                    0,
                    0,
                    dl.viewport.w.round().max(1.0) as u32,
                    dl.viewport.h.round().max(1.0) as u32,
                );
                at = plan.quad + 1;
            }
        }
        self.draw_quads(pass, dl, at..range.end, prep);
    }

    /// Draws every group's picture into its texture, deepest first: one
    /// pass per depth, each group through a viewport that moves its
    /// bounds onto its place, cut to that place.
    fn draw_groups(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dl: &DisplayList,
        prep: &Prepared,
        pictures: &[Option<wgpu::BindGroup>; 2],
    ) {
        if self.groups.is_empty() {
            return;
        }
        let (vw, vh) = (dl.viewport.w.max(1.0), dl.viewport.h.max(1.0));
        let mut cleared = [false; 2];
        for depth in (0..self.group_depths.len()).rev() {
            let t = depth % 2;
            let Some(view) = self.group_targets.view(t) else {
                continue;
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("kui.groups"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // Once a frame: the groups drawn into it two
                        // depths apart keep each other's places.
                        load: if cleared[t] {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            cleared[t] = true;
            // All pictures in this pass draw from the same frame slot.
            let frame = &self.slots[self.slot];
            pass.set_vertex_buffer(0, frame.buf.slice(frame.instances_at..));
            for &i in self.group_depths.get(depth) {
                let g = &self.groups[i as usize];
                if g.w == 0 || g.h == 0 {
                    continue;
                }
                let [ox, oy] = g.offset();
                pass.set_viewport(ox, oy, vw, vh, 0.0, 1.0);
                pass.set_scissor_rect(g.at.0, g.at.1, g.w, g.h);
                self.draw_span(&mut pass, dl, g.begin + 1..g.end, i, prep, pictures);
            }
        }
    }

    /// Draw one plain span without changing the order of its instances.
    fn draw_plain(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        dl: &DisplayList,
        range: std::ops::Range<u32>,
    ) {
        let quads = self.quad_pipelines();
        let Some(specialized) = &quads.specialized else {
            pass.set_pipeline(&quads.general);
            let packed = self.visibility.range(range);
            if !packed.is_empty() {
                pass.draw(0..6, packed);
            }
            return;
        };
        batches::plain(&dl.quads, range, |kind, run| {
            let packed = self.visibility.range(run);
            if packed.is_empty() {
                return;
            }
            pass.set_pipeline(match kind {
                batches::Pipeline::Solid => &specialized[0],
                batches::Pipeline::Mask => &specialized[1],
                batches::Pipeline::General => &quads.general,
            });
            pass.draw(0..6, packed);
        });
    }

    fn draw_quads(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        dl: &DisplayList,
        range: std::ops::Range<u32>,
        prep: &Prepared,
    ) {
        if range.is_empty() {
            return;
        }
        let frame = &self.slots[self.slot];
        if prep.fragment_pipelines.is_empty()
            && prep.texture_binds.is_empty()
            && dl.sprite_draws.is_empty()
        {
            // Ordinary quads need no texture/fragment binding changes.
            pass.set_bind_group(0, &frame.bind, &[]);
            self.draw_plain(pass, dl, range);
            return;
        }
        let mut run_start = range.start;
        let mut on_quads = false;
        let mut last_fragment = None;
        let mut texture_until = None;
        let mut i = range.start;
        while i < range.end {
            let q = &dl.quads[i as usize];
            if !matches!(
                q.kind,
                QuadKind::Fragment | QuadKind::Texture | QuadKind::Sprites
            ) {
                i += 1;
                continue;
            }
            if i > run_start {
                if !on_quads {
                    pass.set_bind_group(0, &frame.bind, &[]);
                    on_quads = true;
                }
                self.draw_plain(pass, dl, run_start..i);
            }
            // `uv[0]` is the index into the side list, which is also this
            // fragment's parameter slot, or this texture's bind.
            let slot = q.uv[0] as usize;
            if q.kind == QuadKind::Sprites {
                self.draw_sprites(pass, dl, prep, slot);
                on_quads = false;
                last_fragment = None;
                texture_until = None;
            } else if q.kind == QuadKind::Texture {
                if let Some(&Some(index)) = prep.texture_binds.get(slot) {
                    // Changing only the image leaves the texture pipeline active.
                    if texture_until != Some(i) {
                        pass.set_pipeline(&self.quad_pipelines().general);
                    }
                    pass.set_bind_group(0, &prep.image_groups[index], &[]);
                    on_quads = false;
                    let end =
                        batches::texture_end(&dl.quads, i..range.end, &prep.texture_binds, index);
                    texture_until = Some(end);
                    pass.draw(0..6, self.visibility.range(i..end));
                    i = end;
                    run_start = end;
                    continue;
                }
            } else if let Some(draw) = dl.fragments.get(slot)
                && let Some(pipeline) = prep.fragment_pipelines.get(&draw.id.to_ffi())
            {
                // A fragment reading a texture-backed image takes that
                // image's group 0 — the texture in the atlas's place,
                // `atlas_size` its size — exactly as a texture quad does;
                // one reading the atlas, or nothing, takes the frame's. A
                // texture the device could not make (a degenerate or
                // oversized image) draws the fragment against the atlas
                // with a zero rect, which `kui_sample` reads as no image.
                let image = draw_image_texture(draw)
                    .and_then(|index| prep.texture_binds.get(index).copied().flatten());
                // Adjacent fragments can share the pipeline and image.
                // Group 1 still selects this draw's parameters.
                if last_fragment != Some((i, draw.id, image)) {
                    let group0 = image.map_or(&frame.bind, |index| &prep.image_groups[index]);
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, group0, &[]);
                }
                last_fragment = Some((i + 1, draw.id, image));
                pass.set_bind_group(1, &frame.frag_bind, &[slot as u32 * self.uniform_align]);
                on_quads = false;
                pass.draw(0..6, self.visibility.range(i..i + 1));
            }
            i += 1;
            run_start = i;
        }
        if range.end > run_start {
            if !on_quads {
                pass.set_bind_group(0, &frame.bind, &[]);
            }
            self.draw_plain(pass, dl, run_start..range.end);
        }
    }

    /// Draws one frame and presents it.
    ///
    /// Uploads the atlas when it changed since the last frame (and clears
    /// its `dirty` flag), writes the list's quads to the instance buffer,
    /// draws them over [`Renderer::clear_color`] in one render pass, and
    /// presents. Acquiring the swapchain image blocks while vsync holds
    /// the frame back; that time comes back as
    /// [`RenderReport::vsync_wait_ms`] so a runner can tell pacing from
    /// work.
    ///
    /// Fails without presenting when the surface or the device cannot
    /// take the frame; each [`RenderError`] says what to do next. A
    /// [`Renderer::windowless`] one has nothing to present to and returns
    /// [`RenderError::Skip`], drawing nothing.
    pub fn render(
        &mut self,
        dl: &DisplayList,
        atlas: &mut GlyphAtlas,
    ) -> Result<RenderReport, RenderError> {
        self.surface_ready()?;
        self.sync_atlas(atlas, true);
        atlas.mark_uploaded();
        self.present_display_list(dl)
    }

    /// Presents a display list after its atlas updates were supplied separately.
    #[cfg(target_arch = "wasm32")]
    pub fn render_with_uploaded_atlas(
        &mut self,
        dl: &DisplayList,
    ) -> Result<RenderReport, RenderError> {
        self.surface_ready()?;
        self.present_display_list(dl)
    }

    // Check before atlas synchronization, cache updates, or any queue write.
    fn check_frame(&self) -> Result<(), RenderError> {
        if self.gpu.lost() {
            return Err(RenderError::DeviceLost);
        }
        if self.recording.is_some() {
            return Err(RenderError::Validation);
        }
        Ok(())
    }

    fn surface_ready(&self) -> Result<(), RenderError> {
        self.check_frame()?;
        if self.surface.is_none() {
            return Err(RenderError::Skip);
        }
        Ok(())
    }

    #[cfg(windows)]
    fn wait_dx12(&mut self, timeout_ms: u32) -> Result<(), RenderError> {
        use windows::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::WaitForSingleObject,
        };
        if !self.gpu.0.runner_waits || self.frame_ready {
            return Ok(());
        }
        let surface = self.surface.as_ref().ok_or(RenderError::Skip)?;
        // SAFETY: the HAL guard keeps the surface live. Only this
        // renderer can reconfigure it, and we neither store nor close
        // the borrowed handle. The instance uses DontWait so wgpu
        // won't consume the same signal during acquisition.
        let result = unsafe {
            let dx = surface
                .as_hal::<wgpu::hal::api::Dx12>()
                .ok_or(RenderError::Reconfigure)?;
            let handle = dx.waitable_handle().ok_or(RenderError::Reconfigure)?;
            WaitForSingleObject(handle, timeout_ms)
        };
        match result {
            WAIT_OBJECT_0 => {
                self.frame_ready = true;
                Ok(())
            }
            WAIT_TIMEOUT => Err(RenderError::Skip),
            _ => Err(RenderError::Reconfigure),
        }
    }

    /// Move the swapchain wait ahead of the next turn of the event loop.
    /// Keep only the signal across ResizeBuffers. Holding a texture would
    /// prevent resizing, and dropping it would lose the signal.
    #[cfg(windows)]
    #[doc(hidden)]
    pub fn wait_for_animation(&mut self) {
        if self.frame_latency() == 1 && !self.gpu.lost() {
            // A stalled display falls back to the ordinary acquire.
            let _ = self.wait_dx12(32);
        }
    }

    fn present_display_list(&mut self, dl: &DisplayList) -> Result<RenderReport, RenderError> {
        let prep = self.prepare(dl)?;

        // Acquiring the swapchain image is where vsync backpressure blocks;
        // report it separately so latency graphs show pacing vs work.
        let t_wait = Instant::now();
        #[cfg(windows)]
        self.wait_dx12(1000)?;
        let surface = self.surface.as_ref().expect("checked above");
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Err(RenderError::Skip);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                return Err(RenderError::Reconfigure);
            }
            // The acquire's error went to the device's error handler; if
            // it was the device itself, the lost callback has run by now.
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(if self.gpu.lost() {
                    RenderError::DeviceLost
                } else {
                    RenderError::Validation
                });
            }
        };
        let vsync_wait_ms = t_wait.elapsed().as_secs_f32() * 1e3;
        let surface_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut storage = [0; 64];
        let label = self.frame_label(&mut storage);
        let mut encoder =
            self.gpu
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some(label.unwrap_or("kui")),
                });
        self.draw(&mut encoder, dl, &prep, &surface_view);
        self.submit(encoder.finish());
        self.gpu.queue().present(frame);
        #[cfg(windows)]
        {
            self.frame_ready = false;
        }
        Ok(RenderReport { vsync_wait_ms })
    }

    /// Draws one frame into `target`, a texture the host owns, and submits
    /// it; nothing is presented (backlog C55). What a host compositing kui
    /// with its own content calls each frame in place of
    /// [`Renderer::render`], on a [`Renderer::windowless`] renderer on its
    /// own [`Gpu`]. A window's renderer can draw into one too.
    ///
    /// The target must be [`Renderer::format`] and have
    /// `RENDER_ATTACHMENT` usage; its size is the frame's, in physical
    /// pixels, and should be the list's viewport. It is cleared to
    /// [`Renderer::clear_color`] and holds premultiplied colour. The atlas
    /// is uploaded when it changed and its `dirty` flag cleared, as
    /// [`Renderer::render`] does, so this is the renderer for that core.
    ///
    /// [`RenderError::Validation`] for a target of another format or
    /// without the usage, [`RenderError::DeviceLost`] on a dead device.
    pub fn render_to(
        &mut self,
        dl: &DisplayList,
        atlas: &mut GlyphAtlas,
        target: &wgpu::Texture,
    ) -> Result<(), RenderError> {
        self.check_frame()?;
        if target.format() != self.config.format
            || !target
                .usage()
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(RenderError::Validation);
        }
        self.config.width = target.width();
        self.config.height = target.height();
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("kui") });
        self.render_into(
            dl,
            atlas,
            &mut encoder,
            &view,
            wgpu::LoadOp::Clear(self.clear_color),
        )?;
        self.submit(encoder.finish());
        Ok(())
    }

    /// Draws `dl` into `target` on `encoder`, without acquiring, clearing
    /// unless `load` says so, submitting or presenting. This is the host-pass
    /// form of [`Renderer::render_to`]: a game can record its world and kui's
    /// frame on one encoder and submit them together.
    ///
    /// `target` must be a view of a [`Renderer::format`] texture with
    /// `RENDER_ATTACHMENT` usage. `load` applies to kui's first pass;
    /// `wgpu::LoadOp::Load` preserves what the host already drew. Later passes
    /// needed by blurs and opacity groups always load. To blur existing
    /// host pixels, supply a single-mip, single-layer texture in the
    /// renderer's format with COPY_SRC. Otherwise a loaded host pass
    /// draws the UI without backdrop blur. Views with ambiguous subresource
    /// extents also skip blur on clear. The atlas is uploaded
    /// when changed and its `dirty` flag cleared, as [`Renderer::render`] does,
    /// so this is the renderer for that core.
    ///
    /// One recording may be outstanding per renderer. Another draw or
    /// capture returns [`RenderError::Validation`] until the host submits
    /// this encoder or drops it and calls [`Renderer::discard_recording`].
    /// Call [`Renderer::submit`] after every host command has been recorded:
    /// on a device with mapped frame buffers, that is what unmaps the frame's
    /// slot and asks for it back. Calling the queue directly would leave the
    /// slot mapped while the GPU reads it.
    ///
    /// [`RenderError::DeviceLost`] on a dead device. The view's format and
    /// usage are wgpu's to validate at submission.
    pub fn render_into(
        &mut self,
        dl: &DisplayList,
        atlas: &mut GlyphAtlas,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) -> Result<(), RenderError> {
        self.render_into_with_timestamps(dl, atlas, encoder, target, load, None)
    }

    /// Like [`Self::render_into`], with optional GPU timestamps around the
    /// render pass. The host enables TIMESTAMP_QUERY and resolves its query set
    /// after submission. A timed frame must be a single pass so a partial
    /// measurement cannot be mistaken for the full draw. Uploads are excluded.
    pub fn render_into_with_timestamps(
        &mut self,
        dl: &DisplayList,
        atlas: &mut GlyphAtlas,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) -> Result<(), RenderError> {
        if timestamps.is_some()
            && dl
                .quads
                .iter()
                .any(|q| matches!(q.kind, QuadKind::GroupBegin | QuadKind::Backdrop))
        {
            return Err(RenderError::Validation);
        }
        self.check_frame()?;
        self.sync_atlas(atlas, true);
        atlas.mark_uploaded();
        // A view does not expose the selected mip or layer. Never read
        // another subresource or load stale pixels from our scratch target.
        let src = target.texture();
        let load_host = matches!(load, wgpu::LoadOp::Load);
        let extent = (src.mip_level_count() == 1
            && src.depth_or_array_layers() == 1
            && (!load_host
                || (src.usage().contains(wgpu::TextureUsages::COPY_SRC)
                    && src.format() == self.config.format)))
            .then(|| (src.width(), src.height()));
        let prep = self.prepare_for(dl, false, extent)?;
        if load_host && let Some((frame, _)) = self.backdrop.get() {
            encoder.copy_texture_to_texture(
                src.as_image_copy(),
                frame.texture.as_image_copy(),
                src.size(),
            );
        }
        self.draw_with_load(encoder, dl, &prep, target, load, timestamps);
        self.recording = Some(prep.image_reads);
        Ok(())
    }

    /// Draws `dl` into a texture of its own, the viewport's size, and
    /// reads it back: the frame as the screen would show it, cleared to
    /// [`Renderer::clear_color`] (backlog C55).
    ///
    /// The pixels come back as RGBA, four bytes each, row by row from the
    /// top left, alpha not premultiplied — what `add_image` and
    /// `decode_image` use, so a capture can be shown again as an image.
    /// A `Bgra8Unorm` renderer's are swizzled.
    ///
    /// Takes the atlas without clearing its `dirty` flag — uploading it
    /// when its id, `epoch` or `rev` say this renderer's copy is not
    /// current — so a renderer that is not the core's own, a windowless
    /// one beside a window's, leaves the window's renderer the changes it
    /// has not drawn yet. Waits for the GPU:
    /// [`Renderer::capture_begin`] then [`PendingCapture::wait`], which a
    /// caller that should not wait splits across threads.
    ///
    /// [`RenderError::Validation`] for a list with no viewport, larger
    /// than the device's largest texture, a format other than
    /// `Rgba8Unorm` or `Bgra8Unorm`, or a draw the device refused;
    /// [`RenderError::DeviceLost`] on a dead device.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture(
        &mut self,
        dl: &DisplayList,
        atlas: &GlyphAtlas,
    ) -> Result<Capture, RenderError> {
        self.capture_begin(dl, atlas)?.wait()
    }

    /// Release textures and fragment pipelines removed by this display list.
    /// Drawing normally processes these notices. A host that has already
    /// read the output can also deliver them if presentation is skipped,
    /// even if the window closes before its next frame. Repeating a
    /// removal is harmless. In-flight commands retain their references.
    pub fn retire_removed(&mut self, dl: &DisplayList) {
        for id in &dl.dropped_textures {
            self.texture_binds.remove(&id.to_ffi());
            self.gpu.drop_image_texture(id.to_ffi());
        }
        // And the pipelines of removed fragments — built per handle
        // and shared by every window, so one window's list carries the
        // removal and this is the only eviction they get.
        for id in &dl.dropped_fragments {
            self.gpu.drop_fragment_pipelines(id.to_ffi());
        }
    }

    /// Keep only this drawing's resources on a dedicated capture device.
    /// Recorded packets mint fresh IDs and intermittent captures can miss
    /// a live renderer's drop notifications. In-flight commands retain
    /// their own references. Do not trim a shared presentation device.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn trim_capture_cache(&mut self, dl: &DisplayList) {
        let images: std::collections::HashSet<_> =
            dl.textures.iter().map(|t| t.id.to_ffi()).collect();
        self.texture_binds.retain(|id, _| images.contains(id));
        self.gpu.retain_drawing(&images, dl);
    }

    /// [`Renderer::capture`]'s first half: the frame drawn and its
    /// readback submitted, and nothing waited for. The pixels are the
    /// [`PendingCapture`]'s, which any thread may wait on, so a recording
    /// draws each frame on the thread that has the core and leaves the
    /// GPU's wait and the copy out to another (backlog C56). About half a
    /// millisecond of CPU at 3456 by 2234, where the whole capture is ten.
    ///
    /// The same errors as [`Renderer::capture`], for what can be known at
    /// the submit.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture_begin(
        &mut self,
        dl: &DisplayList,
        atlas: &GlyphAtlas,
    ) -> Result<PendingCapture, RenderError> {
        self.check_frame()?;
        let format = self.config.format;
        let bgra = match format {
            wgpu::TextureFormat::Rgba8Unorm => false,
            wgpu::TextureFormat::Bgra8Unorm => true,
            _ => return Err(RenderError::Validation),
        };
        let (w, h) = (
            dl.viewport.w.round().max(0.0) as u32,
            dl.viewport.h.round().max(0.0) as u32,
        );
        let max = self.gpu.device().limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > max || h > max {
            return Err(RenderError::Validation);
        }
        let device = self.gpu.device().clone();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let target = match self.capture_target.take() {
            Some(t) if (t.width(), t.height()) == (w, h) => t,
            _ => device.create_texture(&wgpu::TextureDescriptor {
                label: Some("kui.capture"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            }),
        };
        let bpr = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kui.capture"),
            size: bpr as u64 * h as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.config.width = w;
        self.config.height = h;
        self.sync_atlas(atlas, false);
        let prep = self.prepare(dl)?;
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("kui") });
        self.draw(&mut encoder, dl, &prep, &view);
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(h),
                },
            },
            target.size(),
        );
        self.submit(encoder.finish());
        self.capture_target = Some(target);
        // What the device refused is known by the submit.
        if pollster::block_on(scope.pop()).is_some() {
            return Err(if self.gpu.lost() {
                RenderError::DeviceLost
            } else {
                RenderError::Validation
            });
        }
        let mapped = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(MAP_PENDING));
        buf.slice(..).map_async(wgpu::MapMode::Read, {
            let mapped = mapped.clone();
            move |r| {
                let state = if r.is_ok() { MAP_DONE } else { MAP_FAILED };
                mapped.store(state, std::sync::atomic::Ordering::Release);
            }
        });
        Ok(PendingCapture {
            gpu: self.gpu.clone(),
            buf,
            mapped,
            width: w,
            height: h,
            bpr,
            bgra,
        })
    }

    /// The CPU half of a frame: the instances, the blurs, the globals and
    /// fragment parameters written where the draw reads them, the
    /// texture-backed images' bind groups and the fragments' pipelines.
    /// The atlas is the caller's to sync first.
    fn prepare(&mut self, dl: &DisplayList) -> Result<Prepared, RenderError> {
        self.prepare_for(dl, true, Some((self.config.width, self.config.height)))
    }

    fn prepare_for(
        &mut self,
        dl: &DisplayList,
        owned_target: bool,
        backdrop_extent: Option<(u32, u32)>,
    ) -> Result<Prepared, RenderError> {
        #[cfg(test)]
        let started = std::time::Instant::now();
        #[cfg(test)]
        let locks = self
            .gpu
            .0
            .texture_map_locks
            .load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(test)]
        let uploads = self
            .gpu
            .0
            .image_uploads
            .load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(test)]
        {
            self.image_work = ImageWork::default();
        }
        if let Some(g) = &mut self.ground
            && let Some(uv) = g.pending_uv.take()
        {
            self.gpu
                .queue()
                .write_buffer(&g.uv, 0, bytemuck::cast_slice(&uv));
        }
        self.instances.clear();
        let mut any_backdrop = false;
        let mut any_group = false;
        let mut outlines = Vec::new();
        // Host views may address a smaller mip. Hardware scissors use target
        // pixels, so optimize only a known, matching surface/capture extent.
        let outline_viewport = owned_target
            && dl.viewport.w == self.config.width as f32
            && dl.viewport.h == self.config.height as f32;
        self.visibility.reset();
        for (i, q) in dl.quads.iter().enumerate() {
            if outline_viewport
                && q.kind == QuadKind::Solid
                && q.border_w > 0.
                && let Some(plan) = outline::plan(i as u32, q, &dl.clip_of(q), dl.viewport)
            {
                outlines.push(plan);
            }
            any_backdrop |= q.kind == QuadKind::Backdrop;
            any_group |= q.kind == QuadKind::GroupBegin;
            if !any_group {
                self.visibility.visit(dl, i as u32, q);
            }
        }
        // Group plans patch instances by marker index and render in their
        // own viewports. Keep the original numbering for the entire frame.
        if any_group {
            self.visibility.reset();
        }
        let required = SlotSize::required(
            self.visibility.len(dl),
            dl.fragments.len() + dl.sprite_draws.len(),
            self.uniform_align,
            self.max_buffer_size,
        )?;
        // A sprite marker occupies only one frame slot, but the separate
        // immutable vertex buffer must also fit the host device's limit.
        if dl
            .sprite_draws
            .iter()
            .any(|s| sprites::buffer_size(&s.draw.buffer) > self.max_buffer_size)
        {
            return Err(RenderError::Validation);
        }
        if any_group {
            self.instances.extend(
                dl.quads
                    .iter()
                    .map(|q| instance_of(q, &dl.clips, &dl.textures)),
            );
        }
        self.plan_backdrops(dl, if any_backdrop { backdrop_extent } else { None });
        self.plan_groups(dl, any_group);
        let globals = Globals {
            viewport: [dl.viewport.w.max(1.0), dl.viewport.h.max(1.0)],
            atlas_size: [self.atlas_size as f32, self.atlas_size as f32],
            time: dl.time,
            scale: dl.scale,
            _pad: [0.0; 2],
        };
        self.fragment_bytes.clear();
        if !dl.fragments.is_empty() {
            let align = self.uniform_align as usize;
            self.fragment_bytes.resize(dl.fragments.len() * align, 0);
            for (i, draw) in dl.fragments.iter().enumerate() {
                let uv = draw.image.uv();
                let slot = FragmentParams {
                    params: draw.params,
                    image: [uv[0] as f32, uv[1] as f32, uv[2] as f32, uv[3] as f32],
                };
                let at = i * align;
                self.fragment_bytes[at..at + std::mem::size_of::<FragmentParams>()]
                    .copy_from_slice(bytemuck::bytes_of(&slot));
            }
        }
        let sprite_buffers = self.prepare_sprites(dl);
        self.write_frame(dl, &globals, required);

        self.retire_removed(dl);
        // A drop or replacement carried by another window can stale
        // local binds. Steady frames need no shared map lock.
        if self.image_frame == u64::MAX {
            self.texture_binds.clear();
            self.image_frame = 0;
            self.image_globals_since = 1;
        }
        self.image_frame += 1;
        self.gpu
            .refresh_texture_binds(&mut self.texture_epoch, &mut self.texture_binds);
        let mut image_reads = ImageReads::new();
        let mut texture_binds = Vec::new();
        let mut image_groups = Vec::new();
        if !dl.textures.is_empty() {
            // A texture can appear as an ordinary image before its shader
            // draw. Resolve clock dependencies by image id before deduping.
            let clocked = clocked_textures(dl);
            let shared = Globals {
                atlas_size: [0.; 2],
                time: 0.,
                ..globals
            };
            if bytemuck::bytes_of(&self.image_globals) != bytemuck::bytes_of(&shared) {
                self.image_globals = shared;
                self.image_globals_since = self.image_frame;
            }
            texture_binds.reserve(dl.textures.len());
            for (draw, px) in dl.textures.iter().zip(&dl.texture_pixels) {
                let id = draw.id.to_ffi();
                let cached = self
                    .texture_binds
                    .get(&id)
                    .filter(|b| b.texture.matches(px));
                if let Some(b) = cached.filter(|b| b.prepared == (self.image_frame, px.rev)) {
                    texture_binds.push(Some(b.frame_index));
                    continue;
                }
                if !cached.is_some_and(|b| b.texture.acquire(&self.gpu, px, &mut image_reads)) {
                    let Some(texture) = self.gpu.image_texture(id, px, &mut image_reads) else {
                        texture_binds.push(None);
                        continue;
                    };
                    let device = self.gpu.device();
                    let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("kui.image.globals"),
                        size: std::mem::size_of::<Globals>() as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    let bindings = self.bindings.get(&self.gpu);
                    let bind = create_bind_group(
                        device,
                        &bindings.bind_layout,
                        &globals_buf.as_entire_buffer_binding(),
                        &texture.view,
                        &bindings.samplers,
                    );
                    self.texture_binds.insert(
                        id,
                        TextureBind {
                            clock: 0.,
                            texture,
                            prepared: (0, 0),
                            frame_index: 0,
                            globals: globals_buf,
                            bind,
                        },
                    );
                }
                let b = self.texture_binds.get_mut(&id).expect("resolved texture");
                if b.prepared.0 < self.image_globals_since
                    || (b.clock != globals.time && clocked.contains(&id))
                {
                    b.clock = globals.time;
                    #[cfg(test)]
                    {
                        self.image_work.writes += 1;
                    }
                    let mine = Globals {
                        time: b.clock,
                        atlas_size: [b.texture.width as f32, b.texture.height as f32],
                        ..shared
                    };
                    self.gpu
                        .queue()
                        .write_buffer(&b.globals, 0, bytemuck::bytes_of(&mine));
                }
                b.prepared = (self.image_frame, px.rev);
                b.frame_index = image_groups.len();
                image_groups.push(b.bind.clone());
                texture_binds.push(Some(b.frame_index));
            }
        }

        // Each fragment's pipeline built if this device has not seen the
        // handle before (its parameters went into the frame slot with the
        // instances). Skipped whole on a frame that draws no fragment.
        let mut fragment_pipelines = FramePipelines::new();
        for (draw, source) in dl.fragments.iter().zip(&dl.fragment_sources) {
            let id = draw.id.to_ffi();
            fragment_pipelines.entry(id).or_insert_with(|| {
                self.gpu.fragment_pipeline(
                    id,
                    source,
                    self.config.format,
                    &self.bindings.get(&self.gpu).fragment_layouts,
                )
            });
        }
        #[cfg(test)]
        {
            self.image_work.prepare = started.elapsed();
            self.image_work.map_locks = self
                .gpu
                .0
                .texture_map_locks
                .load(std::sync::atomic::Ordering::Relaxed)
                - locks;
            self.image_work.uploads = self
                .gpu
                .0
                .image_uploads
                .load(std::sync::atomic::Ordering::Relaxed)
                - uploads;
        }
        Ok(Prepared {
            sprite_buffers,
            image_reads,
            image_groups,
            outlines,
            texture_binds,
            fragment_pipelines,
        })
    }

    /// The GPU half of a frame: its passes into `surface_view` — the
    /// surface's image, or a texture a host or a capture handed in — over
    /// what [`Renderer::prepare`] wrote.
    fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dl: &DisplayList,
        prep: &Prepared,
        surface_view: &wgpu::TextureView,
    ) {
        self.draw_with_load(
            encoder,
            dl,
            prep,
            surface_view,
            wgpu::LoadOp::Clear(self.clear_color),
            None,
        );
    }

    /// The same, with the first pass's load operation in the caller's hands.
    fn draw_with_load(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dl: &DisplayList,
        prep: &Prepared,
        surface_view: &wgpu::TextureView,
        first_load: wgpu::LoadOp<wgpu::Color>,
        mut timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        // The groups' pictures first, each pass reading only the
        // pictures one depth deeper (ADR 0056), bound in the atlas's place
        // with this frame's globals.
        let pictures: [Option<wgpu::BindGroup>; 2] = if self.groups.is_empty() {
            [None, None]
        } else {
            let frame = &self.slots[self.slot];
            let bindings = self.bindings.get(&self.gpu);
            [0, 1].map(|t| {
                self.group_targets.view(t).map(|view| {
                    create_bind_group(
                        self.gpu.device(),
                        &bindings.bind_layout,
                        &globals_binding(&frame.buf),
                        view,
                        &bindings.samplers,
                    )
                })
            })
        };
        self.draw_groups(encoder, dl, prep, &pictures);
        // A frame that blurs draws into the offscreen copy, so what it has
        // drawn can be read back, and breaks its pass at each blur
        // (backlog F129); one that does not draws to the surface in one
        // pass, as it always has.
        let blurring = !self.blurs.is_empty();
        let offscreen = match (&self.backdrop_pipes, self.backdrop.get(), blurring) {
            (Some(p), Some((f, s)), true) => Some((p, f, s)),
            _ => None,
        };
        let target = offscreen.map_or(surface_view, |(_, f, _)| &f.view);
        let end = dl.quads.len() as u32;
        let mut start = 0u32;
        let mut next = 0usize;
        let mut storage = [0; 64];
        let frame_label = self.frame_label(&mut storage);
        loop {
            let stop = self.blurs.get(next).map_or(end, |b| b.quad);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(frame_label.unwrap_or("kui")),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: if next == 0 {
                                first_load
                            } else {
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: timestamps.take(),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                // The ground first, opaque over the clear, so everything
                // the frame paints with alpha blends over it.
                if next == 0
                    && let Some(g) = &self.ground
                {
                    pass.set_pipeline(&g.pipeline);
                    pass.set_bind_group(0, &g.bind, &[]);
                    pass.draw(0..4, 0..1);
                }
                // The blur the last pass stopped for, written back before
                // anything after its quad draws over it.
                if let Some(((pipes, frame, scratch), b)) =
                    offscreen.zip(next.checked_sub(1).and_then(|i| self.blurs.get(i)))
                {
                    let slot = (next - 1) as u32 * self.uniform_align;
                    backdrop::composite(&mut pass, pipes, scratch, b, slot);
                    pass.set_scissor_rect(0, 0, frame.size.0, frame.size.1);
                }
                if start < stop {
                    let frame = &self.slots[self.slot];
                    pass.set_vertex_buffer(0, frame.buf.slice(frame.instances_at..));
                    self.draw_span(&mut pass, dl, start..stop, groups::FRAME, prep, &pictures);
                }
            }
            let (Some(b), Some((pipes, frame, scratch))) = (self.blurs.get(next), offscreen) else {
                break;
            };
            let slot = next as u32 * self.uniform_align;
            backdrop::record(encoder, pipes, frame, scratch, b, slot);
            start = b.quad + 1;
            next += 1;
        }
        if let Some((pipes, frame, _)) = offscreen {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("kui.backdrop.blit"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: surface_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipes.blit);
            pass.set_bind_group(0, &frame.blit, &[0]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Releases a host recording after the host drops its encoder or
    /// command buffer. The abandoned commands must never be submitted.
    /// Queue uploads are still valid and the slot remains ready for reuse.
    pub fn discard_recording(&mut self) {
        self.recording = None;
    }

    /// Submits a frame's commands, its frame slot unmapped around them on a
    /// device with mapped frames and asked for again after submission. A host
    /// using [`Renderer::render_into`] calls this after recording its world
    /// and kui's frame, rather than calling the queue directly.
    pub fn submit(&mut self, commands: wgpu::CommandBuffer) {
        let mapped = self.gpu.0.mapped_frames;
        let Some(slot) = self.slots.get(self.slot) else {
            // The host can submit commands before recording any UI.
            self.gpu.queue().submit([commands]);
            return;
        };
        if mapped {
            slot.ready
                .store(false, std::sync::atomic::Ordering::Relaxed);
            slot.buf.unmap();
        }
        self.gpu.queue().submit([commands]);
        self.recording = None;
        if mapped {
            // Back to the CPU once the GPU is done with it, which the next
            // frame's poll or a later submit notices.
            let ready = slot.ready.clone();
            slot.buf.map_async(wgpu::MapMode::Write, .., move |r| {
                if r.is_ok() {
                    ready.store(true, std::sync::atomic::Ordering::Release);
                }
            });
        }
    }
}

// Waited on from a recording's thread (kui-native's `Captures`).
#[cfg(not(target_arch = "wasm32"))]
const _: fn() = || {
    fn send<T: Send>() {}
    send::<PendingCapture>();
};

#[cfg(not(target_arch = "wasm32"))]
const MAP_PENDING: u8 = 0;
#[cfg(not(target_arch = "wasm32"))]
const MAP_DONE: u8 = 1;
#[cfg(not(target_arch = "wasm32"))]
const MAP_FAILED: u8 = 2;

/// A frame [`Renderer::capture_begin`] drew and asked back, on its way:
/// [`PendingCapture::wait`] has the pixels. `Send`, so the wait and the
/// copy out may be another thread's.
#[cfg(not(target_arch = "wasm32"))]
pub struct PendingCapture {
    gpu: Gpu,
    buf: wgpu::Buffer,
    mapped: std::sync::Arc<std::sync::atomic::AtomicU8>,
    width: u32,
    height: u32,
    bpr: u32,
    bgra: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl PendingCapture {
    /// Waits for the GPU and copies the frame out, as [`Renderer::capture`]
    /// returns it. [`RenderError::DeviceLost`] when the device went before
    /// it was done, [`RenderError::Validation`] when the readback failed.
    pub fn wait(self) -> Result<Capture, RenderError> {
        let device = self.gpu.device();
        let failed = |gpu: &Gpu| {
            if gpu.lost() {
                RenderError::DeviceLost
            } else {
                RenderError::Validation
            }
        };
        // Polled until this readback's own callback has run. The device
        // is the process's, and a poll runs the callbacks it collected
        // after letting go of the device: a capture on another thread may
        // have collected this one's and not run it yet, while this
        // thread's poll, finding nothing left to wait for, returns — read
        // as a failed readback on Mesa's software Vulkan with tests
        // capturing in parallel (backlog F225). A failed map, a lost
        // device or the deadline ends it.
        //
        // `Poll`, never `Wait`: a waiting poll reads the fence, and when
        // another thread's poll retires every submission before this one
        // looks at the queue, wgpu-core's check that an empty queue's
        // fence has reached the wait panics ("If the queue is empty, the
        // current submission index (1) should be at least the wait
        // submission index (4)", on Metal, smoke.yml on b21aa38e). A
        // plain poll asserts nothing; the sleep between is the wait.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.mapped.load(std::sync::atomic::Ordering::Acquire) == MAP_PENDING
            && !self.gpu.lost()
            && std::time::Instant::now() < deadline
        {
            let _ = device.poll(wgpu::PollType::Poll);
            if self.mapped.load(std::sync::atomic::Ordering::Acquire) == MAP_PENDING {
                std::thread::sleep(std::time::Duration::from_micros(250));
            }
        }
        if self.mapped.load(std::sync::atomic::Ordering::Acquire) != MAP_DONE {
            return Err(failed(&self.gpu));
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let mut rgba = Vec::with_capacity(w * h * 4);
        {
            let data = self
                .buf
                .slice(..)
                .get_mapped_range()
                .map_err(|_| failed(&self.gpu))?;
            for row in data.chunks(self.bpr as usize).take(h) {
                rgba.extend_from_slice(&row[..w * 4]);
            }
        }
        self.buf.unmap();
        straighten(&mut rgba, self.bgra);
        Ok(Capture {
            width: self.width,
            height: self.height,
            rgba,
        })
    }
}

/// What [`Renderer::prepare`] leaves the draw: per texture draw, the
/// image whose bind group it uses (`None` draws nothing), and per
/// fragment draw, its pipeline.
struct Prepared {
    sprite_buffers: Vec<sprites::Buffer>,
    image_reads: ImageReads,
    outlines: Vec<outline::Plan>,
    // Resolve the hash table once during preparation. Encoding indexes
    // a compact list of distinct bindings even for alternating images.
    texture_binds: Vec<Option<usize>>,
    image_groups: Vec<wgpu::BindGroup>,
    fragment_pipelines: FramePipelines,
}

/// A frame read back by [`Renderer::capture`]: `width` by `height` pixels
/// in physical px, RGBA, four bytes each, row by row from the top left,
/// alpha not premultiplied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Premultiplied pixels, as a target holds them, to straight RGBA:
/// swizzled from BGRA when `bgra`, each colour divided by its alpha where
/// the alpha is neither 0 nor 255. A frame over an opaque clear is all
/// 255, and only the swizzle costs anything: sixteen pixels at a time are
/// swizzled and their alphas' least and most read in one pass, and only a
/// block holding an alpha between is walked again to divide (backlog C57).
#[cfg(not(target_arch = "wasm32"))]
fn straighten(px: &mut [u8], bgra: bool) {
    let (blocks, rest) = px.as_chunks_mut::<64>();
    for b in blocks {
        let (least, most) = swizzle_block(b, bgra);
        if least == 255 || most == 0 {
            continue;
        }
        for p in b.as_chunks_mut::<4>().0 {
            divide_by_alpha(p);
        }
    }
    for p in rest.as_chunks_mut::<4>().0 {
        if bgra {
            p.swap(0, 2);
        }
        divide_by_alpha(p);
    }
}

/// Sixteen pixels swizzled from BGRA when `bgra`, and their least and
/// most alpha. `vld4q` splits the block into one register a channel, so
/// the swizzle is which register is stored where.
#[cfg(target_arch = "aarch64")]
fn swizzle_block(b: &mut [u8; 64], bgra: bool) -> (u8, u8) {
    use std::arch::aarch64::*;
    // SAFETY: NEON is part of every aarch64 target Rust supports, and the
    // load and the store read and write exactly the block's 64 bytes.
    unsafe {
        let v = vld4q_u8(b.as_ptr());
        if bgra {
            vst4q_u8(b.as_mut_ptr(), uint8x16x4_t(v.2, v.1, v.0, v.3));
        }
        (vminvq_u8(v.3), vmaxvq_u8(v.3))
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "wasm32")))]
use swizzle_words as swizzle_block;

/// Sixteen pixels swizzled from BGRA when `bgra`, and their least and
/// most alpha — as words, which the compiler vectorizes. The block step
/// off aarch64, and what the NEON one is tested against on it.
#[cfg_attr(all(target_arch = "aarch64", not(test)), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
fn swizzle_words(b: &mut [u8; 64], bgra: bool) -> (u8, u8) {
    let (mut least, mut most) = (255u8, 0u8);
    for p in b.as_chunks_mut::<4>().0 {
        if bgra {
            let v = u32::from_le_bytes(*p);
            *p = ((v & 0xff00_ff00) | ((v >> 16) & 0xff) | ((v & 0xff) << 16)).to_le_bytes();
        }
        least = least.min(p[3]);
        most = most.max(p[3]);
    }
    (least, most)
}

/// One straight pixel from a premultiplied one: each colour times 255
/// over the alpha, rounded, where the alpha is neither 0 nor 255.
#[inline(always)]
#[cfg(not(target_arch = "wasm32"))]
fn divide_by_alpha(p: &mut [u8; 4]) {
    let a = p[3];
    if a != 0 && a != 255 {
        let row = &unpremultiply()[a as usize];
        for c in &mut p[..3] {
            *c = row[*c as usize];
        }
    }
}

/// `(c × 255 + a / 2) / a`, at most 255, for every alpha `a` and colour
/// `c`: the division [`straighten`] makes three times a translucent
/// pixel, looked up. 64 KB, built the first time a capture holds one.
#[cfg(not(target_arch = "wasm32"))]
fn unpremultiply() -> &'static [[u8; 256]; 256] {
    static TABLE: std::sync::OnceLock<Box<[[u8; 256]; 256]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = Box::new([[0u8; 256]; 256]);
        for a in 1..256u32 {
            for c in 0..256u32 {
                t[a as usize][c as usize] = ((c * 255 + a / 2) / a).min(255) as u8;
            }
        }
        t
    })
}

/// The `textures` entry a fragment draw reads its image from, if its
/// image has a texture of its own.
/// Every group's fade folded into the instances of its run, and its
/// picture drawn as nothing: the frame as it would be with groups off,
/// for groups too many for the device's textures.
fn fold_groups(quads: &[Quad], instances: &mut [Instance]) {
    let mut fades: Vec<f32> = Vec::new();
    let mut k = 1.0f32;
    for (q, inst) in quads.iter().zip(instances) {
        match q.kind {
            QuadKind::GroupBegin => {
                fades.push(q.color.a);
                k *= q.color.a;
            }
            QuadKind::GroupEnd => {
                fades.pop();
                k = fades.iter().product();
                inst.size = [0.0, 0.0];
            }
            // A shadow carries its knock-out's radius in the border's
            // alpha.
            QuadKind::Shadow => inst.color[3] *= k,
            _ => {
                inst.color[3] *= k;
                inst.border_color[3] *= k;
            }
        }
    }
}

fn draw_image_texture(draw: &kui_core::FragmentDraw) -> Option<usize> {
    match draw.image {
        kui_core::FragmentImage::Texture { index, .. } => Some(index as usize),
        _ => None,
    }
}

/// Timing details from one [`Renderer::render`] call.
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderReport {
    /// Milliseconds spent blocked acquiring the swapchain image, which is
    /// where vsync backpressure shows up.
    pub vsync_wait_ms: f32,
}

/// A frame that produced no image, and what to do about it.
///
/// Mapped from wgpu's `CurrentSurfaceTexture`; the crate root's example
/// handles every variant.
#[derive(Clone, Copy, Debug)]
pub enum RenderError {
    /// The surface is outdated or lost: call [`Renderer::resize`] with the
    /// window's size and draw again.
    Reconfigure,
    /// Nothing can be presented right now (the window is occluded, or the
    /// acquire timed out): try again next frame.
    Skip,
    /// A host recording is still pending (submit or discard it), the target
    /// is invalid, the frame exceeds the device buffer limit, or the
    /// surface is configured wrong for the window. For
    /// the latter, call
    /// [`Renderer::resize`] with the window's size and draw again. A
    /// surface that stays wrong is best given up with its device.
    Validation,
    /// The device is gone ([`Gpu::lost`]): open a new one, and a renderer
    /// on it for every window.
    DeviceLost,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reconfigure => write!(f, "surface outdated or lost; reconfigure"),
            Self::Skip => write!(f, "no frame available; skip"),
            Self::Validation => write!(f, "surface texture validation error"),
            Self::DeviceLost => write!(f, "device lost; reopen"),
        }
    }
}

impl std::error::Error for RenderError {}

fn create_atlas_texture(device: &wgpu::Device, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("kui.atlas"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Group 0: the globals, a texture — the atlas, or a texture-backed image
/// in its place — and the two samplers.
fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::BufferBinding<'_>,
    view: &wgpu::TextureView,
    samplers: &Samplers,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("kui"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(globals.clone()),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&samplers.linear),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(&samplers.nearest),
            },
        ],
    })
}

fn create_fragment_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("kui.fragment.params"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: buf,
                offset: FRAGMENTS_AT,
                size: std::num::NonZeroU64::new(sprites::UNIFORM_SIZE as u64),
            }),
        }],
    })
}

/// Prints the code and module of a crash to stderr before the process dies (Windows only).
///
/// A fault in a GPU driver, such as one being replaced under the app, ends
/// the process with no line from anyone: it is not a panic, and Windows
/// reports only `0xC000041D` for an exception in a window callback. This
/// installs an unhandled-exception filter that names the exception code
/// and the module the faulting address is in, then lets the crash go on;
/// it is a diagnostic, not a recovery. A crash reporter the host installed
/// first is still called, with its answer returned; one installed after
/// replaces this filter.
///
/// [`Gpu::new`] calls it, so a runner rarely needs to. Installing it more
/// than once is harmless.
#[cfg(windows)]
pub fn report_faults() {
    use std::cell::Cell;
    use windows::Win32::Foundation::{
        EXCEPTION_ACCESS_VIOLATION, EXCEPTION_ILLEGAL_INSTRUCTION, EXCEPTION_IN_PAGE_ERROR,
        EXCEPTION_STACK_OVERFLOW, HMODULE, NTSTATUS, STATUS_FATAL_USER_CALLBACK_EXCEPTION,
    };
    use windows::Win32::Storage::FileSystem::WriteFile;
    use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
    use windows::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_POINTERS, EXCEPTION_RECORD,
        LPTOP_LEVEL_EXCEPTION_FILTER, SetUnhandledExceptionFilter,
    };
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    const CONTINUE_SEARCH: i32 = 0;
    /// The faults a driver ends a process with: the ones remembered for
    /// a callback's `0xC000041D` to be read by.
    const FAULTS: [NTSTATUS; 4] = [
        EXCEPTION_ACCESS_VIOLATION,
        EXCEPTION_ILLEGAL_INSTRUCTION,
        EXCEPTION_IN_PAGE_ERROR,
        EXCEPTION_STACK_OVERFLOW,
    ];
    /// The filter this one replaced, called after it; set once, with the
    /// two handlers, by the one call that installs them.
    static PREVIOUS: std::sync::OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = std::sync::OnceLock::new();
    thread_local! {
        /// The last fault this thread saw, code and address, handled or
        /// not. A `const` cell with no destructor: a plain thread-local
        /// slot, read and written without allocating or registering
        /// anything, from inside an exception.
        static LAST: Cell<Option<(i32, usize)>> = const { Cell::new(None) };
    }

    /// Remembers a fault; says nothing and handles nothing.
    unsafe extern "system" fn remember(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system hands a valid record for the exception.
        if let Some(record) =
            (unsafe { info.as_ref() }).and_then(|i| unsafe { i.ExceptionRecord.as_ref() })
            && FAULTS.contains(&record.ExceptionCode)
        {
            let seen = (record.ExceptionCode.0, record.ExceptionAddress as usize);
            let _ = LAST.try_with(|l| l.set(Some(seen)));
        }
        CONTINUE_SEARCH
    }

    /// The first fault on a record's chain of nested exceptions, past the
    /// record itself; a few links, since a chain is one or two long and a
    /// broken one is not worth following further.
    fn nested(record: &EXCEPTION_RECORD) -> Option<(i32, usize)> {
        let mut at = record.ExceptionRecord;
        for _ in 0..4 {
            // SAFETY: a nested record the system chained to this one.
            let inner = unsafe { at.as_ref() }?;
            if FAULTS.contains(&inner.ExceptionCode) {
                return Some((inner.ExceptionCode.0, inner.ExceptionAddress as usize));
            }
            at = inner.ExceptionRecord;
        }
        None
    }

    /// Writes one crash's line to stderr, straight to the handle: no
    /// `eprintln!`, which takes a lock and, on a console, converts
    /// through a stack buffer eight kilobytes deep — more than a stack
    /// overflow leaves.
    fn say(code: i32, at: usize, escaped: Option<i32>) {
        let mut module = HMODULE::default();
        let mut name = [0u16; 260];
        // SAFETY: `at` is only looked up, never read; the buffers are ours.
        let found = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                windows::core::PCWSTR(at as *const u16),
                &mut module,
            )
        }
        .is_ok();
        let path = found.then(|| {
            // SAFETY: the module was just found; the buffer is ours.
            let n = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
            &name[..n.min(name.len())]
        });
        let line = FaultLine::new(code as u32, at, path, escaped.map(|c| c as u32));
        // SAFETY: a handle the process was given, written from our buffer.
        if let Ok(err) = unsafe { GetStdHandle(STD_ERROR_HANDLE) } {
            let mut written = 0u32;
            let _ = unsafe { WriteFile(err, Some(line.bytes()), Some(&mut written), None) };
        }
    }

    /// The crash: said, then handed to the filter before this one.
    unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system hands a valid record for the exception.
        if let Some(record) =
            (unsafe { info.as_ref() }).and_then(|i| unsafe { i.ExceptionRecord.as_ref() })
        {
            let (code, at) = (record.ExceptionCode, record.ExceptionAddress as usize);
            let inner = if code == STATUS_FATAL_USER_CALLBACK_EXCEPTION {
                nested(record).or_else(|| LAST.try_with(Cell::get).ok().flatten())
            } else {
                None
            };
            match inner {
                Some((fault, fault_at)) => say(fault, fault_at, Some(code.0)),
                None => say(code.0, at, None),
            }
        }
        match PREVIOUS.get().copied().flatten() {
            // SAFETY: the filter the system held before ours, called as
            // the system would have called it.
            Some(previous) => unsafe { previous(info) },
            None => CONTINUE_SEARCH,
        }
    }

    PREVIOUS.get_or_init(|| {
        // SAFETY: both handlers read only what the system gives them and
        // write only their own thread-local slot and stderr.
        unsafe {
            AddVectoredExceptionHandler(0, Some(remember));
            SetUnhandledExceptionFilter(Some(filter))
        }
    });
}

/// Prints the code and module of a crash to stderr before the process dies (Windows only).
///
/// On Windows a fault in a GPU driver ends the process with no line from
/// anyone, and this installs the exception filter that names it. On every
/// other platform it does nothing. [`Gpu::new`] calls it, so a runner
/// rarely needs to.
#[cfg(not(windows))]
pub fn report_faults() {}

/// One crash's line for `report_faults`, written into a buffer on the
/// stack: it is said with whatever stack the crash left (a stack
/// overflow leaves the few pages the thread reserved for its handlers)
/// and in a process whose heap may be what faulted, so nothing here
/// allocates. A line too long for it is cut, at a character, and still
/// ends in a newline. Built on every platform so it is tested on every
/// platform; only Windows says one.
#[cfg_attr(not(windows), allow(dead_code))]
struct FaultLine {
    buf: [u8; 640],
    len: usize,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl FaultLine {
    /// `kui: fault <code> at <address> in <module>`, and for a fault that
    /// escaped a window callback, the code it escaped as. `module` is the
    /// UTF-16 path Windows gives; none is a fault outside any module.
    fn new(code: u32, at: usize, module: Option<&[u16]>, escaped: Option<u32>) -> Self {
        use std::fmt::Write;
        let mut line = Self {
            buf: [0; 640],
            len: 0,
        };
        let _ = write!(line, "kui: fault {code:#010x} at {at:#x} in ");
        match module {
            Some(path) => {
                for c in char::decode_utf16(path.iter().copied()) {
                    let _ = line.write_char(c.unwrap_or(char::REPLACEMENT_CHARACTER));
                }
            }
            None => {
                let _ = line.write_str("no module (jit or freed code)");
            }
        }
        if let Some(escaped) = escaped {
            let _ = write!(line, ", escaped from a window callback as {escaped:#010x}");
        }
        // The newline has its byte kept for it (`write_str`).
        line.buf[line.len] = b'\n';
        line.len += 1;
        line
    }

    fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl std::fmt::Write for FaultLine {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        // One byte short of the buffer, for the newline.
        let room = self.buf.len() - 1 - self.len;
        let mut n = s.len().min(room);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn labels_fit_the_full_id_range() {
        let mut buf = [0; 64];
        assert_eq!(
            super::format_label(&mut buf, u64::MAX, u64::MAX),
            "kui.window.18446744073709551615.frame.18446744073709551615"
        );
        assert_eq!(super::format_label(&mut buf, 1, 0), "kui.window.1.frame.0");
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn private_runner_only_omits_unused_indirect_pipelines() {
        use wgpu::InstanceFlags as Flags;
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = if cfg!(windows) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::METAL
        };
        desc.flags = Flags::DEBUG | Flags::VALIDATION_INDIRECT_CALL;
        super::Renderer::direct_draws_only(&mut desc);
        assert_eq!(desc.flags, Flags::DEBUG);
        desc.flags = Flags::VALIDATION | Flags::VALIDATION_INDIRECT_CALL;
        super::Renderer::direct_draws_only(&mut desc);
        assert!(desc.flags.contains(Flags::VALIDATION_INDIRECT_CALL));
        desc.flags = Flags::GPU_BASED_VALIDATION | Flags::VALIDATION_INDIRECT_CALL;
        super::Renderer::direct_draws_only(&mut desc);
        assert!(desc.flags.contains(Flags::VALIDATION_INDIRECT_CALL));
        desc.backends = wgpu::Backends::VULKAN;
        desc.flags = Flags::VALIDATION_INDIRECT_CALL;
        super::Renderer::direct_draws_only(&mut desc);
        assert!(desc.flags.contains(Flags::VALIDATION_INDIRECT_CALL));
    }

    #[cfg(windows)]
    #[test]
    fn only_the_private_dx12_device_gets_a_smaller_descriptor_heap() {
        let (_, policy) = Renderer::runner_instance(GpuOptions::default());
        let defaults = wgpu::Limits::default();
        assert_eq!(
            DevicePolicy::default().limits(wgpu::Backend::Dx12),
            defaults
        );
        assert_eq!(policy.limits(wgpu::Backend::Vulkan), defaults);
        let mut expected = defaults;
        expected.max_non_sampler_bindings = 262_144;
        assert_eq!(policy.limits(wgpu::Backend::Dx12), expected);
    }

    use super::*;

    fn test_gpu() -> Option<Gpu> {
        match pollster::block_on(Gpu::windowless()) {
            Ok(gpu) => Some(gpu),
            Err(e) if std::env::var_os("KUI_REQUIRE_GPU").is_some() => panic!("required GPU: {e}"),
            Err(_) => None,
        }
    }

    #[test]
    fn first_capture_builds_deferred_wgpu_resources_once() {
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        // Windowless renderers are eager. Return to the state a direct
        // Metal window has before its first fallback or capture.
        assert!(renderer.quads.take().is_some());
        assert!(renderer.bindings.0.take().is_some());
        renderer.atlas_tex = None;
        let mut core = kui_core::Core::new();
        let mut ui = core.frame(kui_core::Size::new(16., 16.), 1.);
        ui.leaf(
            kui_core::NodeSpec::column()
                .fill()
                .bg(kui_core::Color::WHITE),
        );
        ui.finish();
        let (dl, atlas) = core.drawn();
        let first = renderer.capture(dl, atlas).unwrap();
        assert!(first.rgba.iter().all(|&byte| byte == 255));
        let layout = renderer.bindings.0.get().unwrap().bind_layout.clone();
        assert_eq!(renderer.capture(dl, atlas).unwrap(), first);
        assert_eq!(renderer.bindings.0.get().unwrap().bind_layout, layout);
    }

    #[test]
    fn loaded_attachment_without_copy_source_skips_only_the_blur() {
        let Some(gpu) = test_gpu() else { return };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut renderer = Renderer::windowless(&gpu, format).unwrap();
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            format,
            dimension: wgpu::TextureDimension::D2,
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            mip_level_count: 1,
            sample_count: 1,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let mut core = kui_core::Core::new();
        let mut ui = core.frame(kui_core::Size::new(32., 32.), 1.);
        ui.leaf(
            kui_core::NodeSpec::column()
                .size(16., 16.)
                .backdrop_blur(4.)
                .bg(kui_core::Color::hex(0xff0000ff)),
        );
        ui.finish();
        let (dl, atlas) = core.output();
        for load in [wgpu::LoadOp::Clear(wgpu::Color::BLUE), wgpu::LoadOp::Load] {
            let mut encoder = gpu.device().create_command_encoder(&Default::default());
            renderer
                .render_into(dl, atlas, &mut encoder, &view, load)
                .unwrap();
            renderer.submit(encoder.finish());
            assert_eq!(
                renderer.blurs.is_empty(),
                matches!(load, wgpu::LoadOp::Load)
            );
            assert_eq!(
                renderer.instances.capacity(),
                0,
                "plain frames pack directly"
            );
        }
    }

    #[test]
    fn cropped_translucent_images_batch_in_order_after_culling() {
        use kui_core::{Color, Core, NodeSpec, Rect, Size};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let id = core.resources.add_image(2, 1, vec![255; 8]);
        assert!(core.update_image(id, 2, 1, vec![255, 0, 0, 128, 0, 0, 255, 128]));
        let mut ui = core.frame(Size::new(12., 16.), 1.);
        for _ in 0..2 {
            ui.image(id, NodeSpec::column().size(8., 8.));
        }
        ui.finish();
        let (src, atlas) = core.drawn();
        let mut dl = DisplayList {
            viewport: src.viewport,
            scale: 1.,
            clips: src.clips.clone(),
            textures: src.textures.clone(),
            texture_pixels: src.texture_pixels.clone(),
            ..Default::default()
        };
        dl.textures[0].uv = [0, 0, 1, 1];
        dl.textures[1].uv = [1, 0, 1, 1];
        let (mut a, mut b) = (src.quads[0], src.quads[1]);
        a.border_w = 1.;
        b.border_w = 1.;
        b.rect = Rect::new(4., 0., 8., 8.);
        let hidden = Quad {
            kind: QuadKind::Solid,
            rect: Rect::new(-20., 0., 10., 8.),
            color: Color::WHITE,
            ..a
        };
        let divider = Quad {
            kind: QuadKind::Solid,
            color: Color::TRANSPARENT,
            border_w: 0.,
            ..a
        };
        dl.quads = vec![a, divider, b];
        let separate = renderer.capture(&dl, atlas).unwrap();
        dl.quads = vec![hidden, a, b, hidden];
        let batched = renderer.capture(&dl, atlas).unwrap();
        assert_eq!(renderer.visibility.len(&dl), 2);
        assert_eq!(separate, batched);
        let overlap = &batched.rgba[24..28];
        assert!(overlap[2] > overlap[0] && overlap[0] > 0, "{overlap:?}");
        dl.quads = vec![hidden; 10000];
        renderer.capture(&dl, atlas).unwrap();
        assert_eq!(renderer.visibility.len(&dl), 0);
    }

    #[test]
    fn area_skips_half_pixel_baseline_spans_and_keeps_both_sides() {
        use kui_core::{Color, Core, Drawing, NodeSpec, Size, Vec2};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let drawing = Drawing::record(|p| {
            p.area([Vec2::new(1., 7.5), Vec2::new(15., 7.5)], 7.5, Color::WHITE);
            p.area(
                [
                    Vec2::new(0., 1.),
                    Vec2::new(4., 1.),
                    Vec2::new(4., 4.5),
                    Vec2::new(8., 4.5),
                    Vec2::new(12., 4.5),
                    Vec2::new(12., 1.),
                    Vec2::new(16., 1.),
                ],
                4.5,
                Color::WHITE,
            );
        })
        .unwrap();
        let mut ui = core.frame(Size::new(16., 10.), 1.);
        ui.configure_root(NodeSpec::row().fill().bg(Color::hex(0x000000ff)));
        ui.canvas(&[drawing], NodeSpec::row().fill());
        ui.finish();
        let (dl, atlas) = core.output();
        assert_eq!(dl.fragments.len(), 2);
        let capture = renderer.capture(dl, atlas).unwrap();
        let pixels = capture.rgba.as_chunks::<4>().0;
        assert_eq!(pixels[2 * 16 + 2], [255; 4]);
        assert_eq!(pixels[2 * 16 + 14], [255; 4]);
        assert_eq!(pixels[4 * 16 + 8], [0, 0, 0, 255]);
        assert_eq!(pixels[7 * 16 + 8], [0, 0, 0, 255]);
    }

    #[test]
    fn transformed_area_ignores_a_zero_width_trip_to_the_baseline() {
        use kui_core::{Color, Core, Drawing, NodeSpec, Size, Vec2};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let drawing = Drawing::record(|p| {
            p.area(
                [
                    Vec2::new(0., 1.),
                    Vec2::new(5., 1.),
                    Vec2::new(5., 9.),
                    Vec2::new(5., 9.),
                    Vec2::new(5., 1.),
                    Vec2::new(10., 1.),
                ],
                9.,
                Color::WHITE,
            );
        })
        .unwrap();
        let mut ui = core.frame(Size::new(15., 10.), 1.);
        ui.configure_root(NodeSpec::row().fill().bg(Color::hex(0x000000ff)));
        ui.canvas(
            &[drawing],
            NodeSpec::row().fill().scale_x(1.5).pivot(0., 0.),
        );
        ui.finish();
        let (dl, atlas) = core.output();
        let capture = renderer.capture(dl, atlas).unwrap();
        // The vertical excursion lands exactly on the centre of pixel 7.
        assert_eq!(capture.rgba.as_chunks::<4>().0[4 * 15 + 7], [255; 4]);
    }

    #[test]
    fn an_area_step_has_the_same_coverage_at_a_strip_cut_as_inside_a_strip() {
        use kui_core::{Color, Core, Drawing, NodeSpec, Size, Vec2};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        for (a, b) in [(1., 5.), (5., 1.)] {
            for x in [5.25, 5.5, 5.75] {
                let mut render = |extra: &[f32]| {
                    let mut points = vec![Vec2::new(0., a)];
                    // Keep the intermediate points after flat-run reduction.
                    points.extend(
                        extra
                            .iter()
                            .enumerate()
                            .map(|(i, &tx)| Vec2::new(tx, a + (i % 2) as f32 * 0.1)),
                    );
                    points.extend([Vec2::new(x, a), Vec2::new(x, b), Vec2::new(10., b)]);
                    let drawing = Drawing::record(|p| p.area(points, 9., Color::WHITE)).unwrap();
                    let mut ui = core.frame(Size::new(10., 10.), 1.);
                    ui.configure_root(NodeSpec::row().fill().bg(Color::hex(0x000000ff)));
                    ui.canvas(&[drawing], NodeSpec::row().fill());
                    ui.finish();
                    let (dl, atlas) = core.output();
                    renderer.capture(dl, atlas).unwrap().rgba[4 * (3 * 10 + 5)]
                };
                let reference = render(&[]);
                assert!(reference > 0 && reference < 255);
                for extra in [
                    &[1., 2., 3.][..],
                    &[1., 2., 3., 4.],
                    &[1., 2., x - 0.4, x - 0.15],
                    &[1., x - 0.45, x - 0.35, x - 0.15],
                    &[1., 2., 3., x - 0.45, x - 0.15],
                    &[1., 2., 3., x - 0.45, x - 0.35, x - 0.15],
                    &[1., 2., 3., x - 0.45, x - 0.35, x - 0.25, x - 0.15],
                ] {
                    assert!(
                        render(extra).abs_diff(reference) <= 1,
                        "{a} {b} {x} {extra:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn dense_area_chunks_cover_each_interior_pixel_once() {
        use kui_core::{Color, Core, Drawing, NodeSpec, Size, Vec2};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        for (scale, xs) in [
            (1., [0., 1., 2., 3., 4., 5.5, 5.5, 10.]),
            (1., [0., 1., 2., 3., 4., 5.5, 5.75, 10.]),
            (1., [0., 1., 2., 3., 5.1, 5.25, 6., 10.]),
            (1.5, [0., 1., 2., 3., 4., 5., 6., 10.]),
            (2., [0., 1., 2., 3., 4., 5., 6., 10.]),
        ] {
            let drawing = Drawing::record(|p| {
                p.area(xs.map(|x| Vec2::new(x, 1.)), 9., Color::hex(0xffffff80));
            })
            .unwrap();
            let w = (10. * scale) as usize;
            let mut ui = core.frame(Size::new(w as f32, 10.), 1.);
            ui.configure_root(NodeSpec::row().fill().bg(Color::hex(0x000000ff)));
            ui.canvas(
                &[drawing],
                NodeSpec::row().fill().scale_x(scale).pivot(0., 0.),
            );
            ui.finish();
            let (dl, atlas) = core.output();
            let capture = renderer.capture(dl, atlas).unwrap();
            let row = &capture.rgba.as_chunks::<4>().0[4 * w + 1..5 * w - 1];
            assert!(
                row[0][0] > 0 && row.iter().all(|p| *p == row[0]),
                "{scale} {xs:?} {row:?}"
            );
        }
    }

    #[test]
    fn compact_sprites_cull_disjoint_edges_before_rounded_clip_coverage() {
        use kui_core::{Color, Core, Drawing, NodeSpec, Size, SpriteFrame, SpriteInstance, Vec2};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let sheet = core.resources.add_image(1, 1, vec![255; 4]);
        for (scale, left, x, width, edge) in [
            (1., 0., 20., 4., 9 * 32 + 20),
            (1.5, 10.6, -43., 43., 14 * 48 + 15),
            (1.5, 1.7, -4., 4., 14 * 48 + 2),
        ] {
            let mut rows = vec![
                SpriteInstance {
                    position: Vec2::new(x, 8.),
                    frame: 0
                };
                1024
            ];
            // A visible sprite forces the batch to survive whole-draw culling.
            rows[0].position = Vec2::new(8., 8.);
            rows[0].frame = 1;
            let layer = Drawing::record(|p| {
                p.sprites(
                    sheet,
                    [width, 4.].map(|w| SpriteFrame {
                        src: [0, 0, 1, 1],
                        size: Size::new(w, 4.),
                    }),
                    rows,
                )
            })
            .unwrap();
            let mut capture = |compact| {
                core.set_compact_sprites(compact);
                let mut ui = core.frame(Size::new(32., 32.), scale);
                ui.configure_root(
                    NodeSpec::column()
                        .fill()
                        .padding(kui_core::Edges {
                            l: left,
                            ..Default::default()
                        })
                        .bg(Color::hex(0x000000ff)),
                );
                ui.canvas(
                    std::slice::from_ref(&layer),
                    NodeSpec::column().size(20., 20.).radius(2.),
                );
                ui.finish();
                let (dl, atlas) = core.output();
                assert_eq!(dl.sprite_draws.len(), usize::from(compact));
                renderer.capture(dl, atlas).unwrap().rgba
            };
            let expected = capture(false);
            let actual = capture(true);
            let edge = 4 * edge;
            assert_eq!(&actual[edge..edge + 4], &[0, 0, 0, 255]);
            assert!(actual == expected, "scale={scale}");
        }
    }

    #[test]
    fn streamed_sprites_match_quad_fallback_across_sheet_changes() {
        use kui_core::{
            Color, Core, Drawing, NodeSpec, Rect, Size, SpriteFrame, SpriteInstance, Vec2,
        };
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        core.set_opacity_groups(true);
        let sheet = core
            .resources
            // Fractional coverage of non-primary colors exposes a different
            // rounding order if only one path premultiplies in the shader.
            .add_image(2, 1, vec![255, 55, 111, 255, 89, 255, 228, 160]);
        let frames = [0, 1].map(|x| SpriteFrame {
            src: [x, 0, 1, 1],
            size: Size::new(4., 4.),
        });
        let layer = Drawing::record(|p| {
            p.rect(Rect::new(0., 0., 10., 8.), Color::hex(0x0000ffff));
            let mut rows = vec![
                SpriteInstance {
                    frame: 0,
                    position: Vec2::new(-40., 0.)
                };
                4096
            ];
            rows[0].position = Vec2::new(-1., 1.125);
            rows[4095] = SpriteInstance {
                frame: 1,
                position: Vec2::new(1.25, 2.125),
            };
            p.sprites(sheet, frames, rows);
            p.rect(Rect::new(3., 2., 1., 1.), Color::WHITE);
        })
        .unwrap();
        let mut capture = |core: &mut Core, compact: bool| {
            core.set_compact_sprites(compact);
            let mut ui = core.frame(Size::new(16., 12.), 2.);
            ui.configure_root(NodeSpec::column().pad(2.));
            ui.canvas(
                std::slice::from_ref(&layer),
                NodeSpec::row().size(10., 8.).radius(2.).opacity(0.8),
            );
            ui.finish();
            let (dl, atlas) = core.output();
            assert_eq!(dl.sprite_draws.len(), usize::from(compact));
            renderer.capture(dl, atlas).unwrap().rgba
        };
        let mut compare = |core: &mut Core| {
            let expected = capture(core, false);
            assert_eq!(capture(core, true), expected);
            expected
        };
        let atlas = compare(&mut core);
        assert!(core.update_image(sheet, 2, 1, vec![255, 0, 0, 255, 0, 0, 255, 160]));
        let texture = compare(&mut core);
        assert_ne!(texture, atlas);
        // The second crop is now invalid. Replaying the same layer must skip it.
        assert!(core.update_image(sheet, 1, 1, vec![255, 0, 0, 255]));
        assert_ne!(compare(&mut core), texture);
    }

    #[test]
    fn persistent_sprites_reuse_geometry_and_follow_texture_updates() {
        use kui_core::{
            Core, Drawing, NodeSpec, Rect, Size, SpriteBuffer, SpriteFrame, SpriteInstance, Vec2,
            VertexShader,
        };
        use std::sync::Arc;
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let image = core
            .resources
            .add_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        let buffer = Arc::new(
            SpriteBuffer::new(
                [SpriteFrame {
                    src: [0, 0, 1, 1],
                    size: Size::new(3., 3.),
                }],
                [SpriteInstance {
                    frame: 0,
                    position: Vec2::ZERO,
                }],
            )
            .unwrap(),
        );
        let shader = VertexShader::new(
            "fn vertex(v: SpriteVertex, p: array<vec4<f32>,4>) -> SpriteVertex {
            var result=v;
            result.position.x += p[0].x;
            result.source.x = p[0].y;
            return result;
        }",
        )
        .unwrap();
        let paint = |core: &mut Core, renderer: &mut Renderer, shift: f32| {
            let layer = Drawing::record(|p| {
                let mut params = [0.; 16];
                params[0] = shift;
                params[1] = 1.;
                p.buffer(image, buffer.clone(), shader.clone(), params);
                p.buffer(image, buffer.clone(), VertexShader::default(), [0.; 16]);
                p.rect(Rect::new(0., 0., 1., 1.), kui_core::Color::WHITE);
            })
            .unwrap();
            let mut ui = core.frame(Size::new(12., 6.), 2.);
            ui.configure_root(
                NodeSpec::column()
                    .fill()
                    .pad(1.)
                    .bg(kui_core::Color::hex(0x000000ff)),
            );
            ui.canvas(&[layer], NodeSpec::row().size(8., 4.));
            ui.finish();
            let (dl, atlas) = core.output();
            assert_eq!(dl.sprite_draws.len(), 2);
            renderer.capture(dl, atlas).unwrap().rgba
        };
        let pixel = |bytes: &[u8], x: usize| -> [u8; 4] {
            let at = 4 * (24 * 2 + x);
            bytes[at..at + 4].try_into().unwrap()
        };
        let first = paint(&mut core, &mut renderer, 3.);
        assert_eq!(pixel(&first, 2), [255; 4]);
        assert_eq!(pixel(&first, 5), [255, 0, 0, 255]);
        assert_eq!(pixel(&first, 8), [0, 255, 0, 255]);

        // A second renderer on the same device shares the geometry. A
        // frame without the drawing must not cause a pipeline rebuild.
        let mut other = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        assert_eq!(paint(&mut core, &mut other, 3.), first);
        drop(other);
        core.frame(Size::new(12., 6.), 2.).finish();
        let (dl, atlas) = core.output();
        renderer.capture(dl, atlas).unwrap();
        let moved = paint(&mut core, &mut renderer, 7.);
        assert_eq!(pixel(&moved, 8), [0, 0, 0, 255]);
        assert_eq!(pixel(&moved, 17), [0, 255, 0, 255]);
        assert_eq!(pixel(&moved, 18), [0, 0, 0, 255]);
        assert!(core.update_image(image, 2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]));
        assert_eq!(
            pixel(&paint(&mut core, &mut renderer, 3.), 8),
            [0, 0, 255, 255]
        );
        assert!(core.update_image(image, 1, 1, vec![255; 4]));
        assert_eq!(
            pixel(&paint(&mut core, &mut renderer, 3.), 8),
            [0, 0, 0, 255]
        );
        assert_eq!(renderer.sprites.compilations, 2);
        assert_eq!(gpu.0.sprite_geometry.uploads(), 1);
        drop(buffer);
        drop(core);
        drop(renderer.prepare_sprites(&DisplayList::default()));
        assert_eq!(gpu.0.sprite_geometry.live_buffers(), 0);
    }

    #[test]
    fn frame_capacity_uses_exact_counts_when_rounding_would_exceed_the_device_limit() {
        let limit = 256 << 20;
        let size = SlotSize::required(540_000, 140_000, 256, limit).unwrap();
        assert_eq!(size.grow(1024, 16, 256, limit), size);
        // A previous frame can also leave a lopsided capacity.
        let smaller = SlotSize::required(400_000, 140_000, 256, limit).unwrap();
        assert_eq!(smaller.grow(1 << 20, 16, 256, limit), smaller);
        let rounded = smaller.grow(1024, 16, 256, limit);
        assert_eq!(rounded.instances, 1 << 19);
        assert_eq!(rounded.uniforms, 1 << 18);
        assert!(matches!(
            SlotSize::required(1 << 20, 1 << 18, 256, limit),
            Err(RenderError::Validation)
        ));
    }

    #[test]
    fn oversized_sprite_buffer_is_rejected_before_upload() {
        use kui_core::{Core, Drawing, NodeSpec, Size, SpriteBuffer};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let image = core.resources.add_image(1, 1, vec![255; 4]);
        let buffer = SpriteBuffer::from_flat(&[0., 0., 1., 1., 4., 4.], &[0.; 128 * 3]).unwrap();
        let bytes = sprites::buffer_size(&buffer);
        let drawing = Drawing::record(|p| {
            p.buffer(image, buffer.into(), Default::default(), [0.; 16]);
        })
        .unwrap();
        let mut ui = core.frame(Size::new(8., 8.), 1.);
        ui.canvas(&[drawing], NodeSpec::row().fill());
        ui.finish();
        let (dl, atlas) = core.output();
        renderer.max_buffer_size = bytes - 1;
        assert!(matches!(
            renderer.capture(dl, atlas),
            Err(RenderError::Validation)
        ));
        assert_eq!(gpu.0.sprite_geometry.uploads(), 0);
        renderer.max_buffer_size = bytes;
        renderer.capture(dl, atlas).unwrap();
        assert_eq!(gpu.0.sprite_geometry.uploads(), 1);
    }

    #[test]
    fn flipped_sprite_clamps_the_inclusive_edge_to_the_crop() {
        use kui_core::{Core, Drawing, NodeSpec, Size, SpriteBuffer, VertexShader};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let image = core
            .resources
            .add_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        let buffer = SpriteBuffer::from_flat(&[0., 0., 1., 1., 4., 4.], &[0., 0.5, 0.]).unwrap();
        let shader = VertexShader::new(
            "fn vertex(v: SpriteVertex, p: array<vec4<f32>,4>) -> SpriteVertex {
                var o = v; o.corner.x = 1.0 - v.corner.x; return o;
            }",
        )
        .unwrap();
        let drawing = Drawing::record(|p| {
            p.buffer(image, buffer.into(), shader, [0.; 16]);
        })
        .unwrap();
        let mut ui = core.frame(Size::new(8., 8.), 1.);
        ui.configure_root(NodeSpec::row().fill().bg(kui_core::Color::hex(0x000000ff)));
        ui.canvas(&[drawing], NodeSpec::row().fill());
        ui.finish();
        let (dl, atlas) = core.output();
        let pixels = renderer.capture(dl, atlas).unwrap().rgba;
        let left_edge = &pixels[32..36];
        assert!(left_edge[0] > 0 && left_edge[1] == 0, "{left_edge:?}");

        // A frame larger than the actual limit returns a controlled error
        // even after a larger slot has already been allocated.
        renderer.max_buffer_size = 256;
        assert!(matches!(
            renderer.capture(dl, atlas),
            Err(RenderError::Validation)
        ));
    }

    #[test]
    fn one_invalid_corner_rejects_the_whole_sprite() {
        use kui_core::{Core, Drawing, NodeSpec, Size, SpriteBuffer, VertexShader};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let image = core.resources.add_image(1, 1, vec![255; 4]);
        let buffer = std::sync::Arc::new(
            SpriteBuffer::from_flat(&[0., 0., 1., 1., 6., 6.], &[0., 3., 3.]).unwrap(),
        );
        for change in [
            "o.source.x += v.corner.x;",
            "o.size.y *= 1.0 - v.corner.x * v.corner.y;",
        ] {
            let shader = VertexShader::new(&format!(
                "fn vertex(v: SpriteVertex, p: array<vec4<f32>,4>) -> SpriteVertex {{
                    var o=v; {change} return o;
                }}"
            ))
            .unwrap();
            let drawing = Drawing::record(|p| {
                p.buffer(image, buffer.clone(), shader, [0.; 16]);
            })
            .unwrap();
            let mut ui = core.frame(Size::new(16., 16.), 1.);
            ui.configure_root(NodeSpec::row().fill().bg(kui_core::Color::hex(0x000000ff)));
            ui.canvas(&[drawing], NodeSpec::row().fill());
            ui.finish();
            let (dl, atlas) = core.output();
            assert_eq!(dl.sprite_draws.len(), 1);
            let pixels = renderer.capture(dl, atlas).unwrap().rgba;
            assert!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [0, 0, 0, 255]),
                "{change}"
            );
        }
    }

    #[test]
    fn fragments_share_the_pipeline_and_keep_their_parameters_after_culling() {
        use kui_core::{Core, NodeSpec, Size};
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        let f = core
            .add_fragment(
                "fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {
                return params[0];
            }",
            )
            .unwrap();
        let mut ui = core.frame(Size::new(4., 8.), 1.);
        for rgba in [[1., 0., 0., 1.], [0., 1., 0., 1.]] {
            ui.fragment(f, &rgba, NodeSpec::column().size(4., 4.));
        }
        ui.finish();
        let (src, atlas) = core.drawn();
        let hidden = Quad {
            kind: QuadKind::Solid,
            rect: kui_core::Rect::new(0., 8., 10., 8.),
            ..src.quads[0]
        };
        let dl = DisplayList {
            viewport: src.viewport,
            scale: 1.,
            clips: src.clips.clone(),
            quads: vec![hidden, src.quads[0], hidden, src.quads[1]],
            fragments: src.fragments.clone(),
            fragment_sources: src.fragment_sources.clone(),
            ..Default::default()
        };
        let capture = renderer.capture(&dl, atlas).unwrap();
        assert_eq!(capture.rgba[..4], [255, 0, 0, 255]);
        assert_eq!(capture.rgba[64..68], [0, 255, 0, 255]);
        assert_eq!(renderer.prepare(&dl).unwrap().fragment_pipelines.len(), 1);
    }

    #[test]
    fn final_projection_selects_the_visible_rows() {
        use kui_core::{Color, Core, NodeSpec, Size};
        let Some(gpu) = test_gpu() else { return };
        let mut r = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut c = Core::new();
        let mut ui = c.frame(Size::new(8., 100.), 1.);
        for _ in 0..10_000 {
            ui.leaf(NodeSpec::row().size(8., 1.).bg(Color::WHITE));
        }
        ui.finish();
        let (dl, atlas) = c.drawn();
        assert_eq!(dl.quads.len(), 10000);
        let small = r.capture(dl, atlas).unwrap();
        assert_eq!(r.visibility.len(dl), 100);
        assert_eq!(small.rgba, vec![255; 8 * 100 * 4]);
        let (dl, atlas) = c.output_for_surface(Size::new(8., 180.));
        let large = r.capture(dl, atlas).unwrap();
        assert_eq!(r.visibility.len(dl), 180);
        assert_eq!(large.rgba, vec![255; 8 * 180 * 4]);
    }

    #[test]
    fn standalone_drawings_bound_capture_resources() {
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = kui_core::Core::new();
        let n = if std::env::var_os("KUI_CAPTURE_STRESS").is_some() {
            1000
        } else {
            4
        };
        for i in 0..n {
            let id = core.resources.add_image(1, 1, vec![255; 4]);
            let width = 1 + i % 2;
            let rgba = if i % 2 == 0 {
                [255, 0, 0, 255]
            } else {
                [0, 255, 0, 255]
            };
            assert!(core.update_image(id, width, 1, rgba.repeat(width as usize)));
            let f = core
                .add_fragment(
                    "fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {
                    return vec4<f32>(1.0);
                }",
                )
                .unwrap();
            let mut ui = core.frame(kui_core::Size::new(8., 16.), 1.);
            ui.image(id, kui_core::NodeSpec::column().size(8., 8.));
            ui.fragment(f, &[], kui_core::NodeSpec::column().size(8., 8.));
            ui.finish();
            let (dl, atlas) = core.drawn();
            renderer.trim_capture_cache(dl);
            let pixels = renderer.capture(dl, atlas).unwrap();
            assert_eq!(pixels.rgba[..4], rgba);
            assert_eq!(renderer.texture_binds.len(), 1);
            assert_eq!(gpu.0.textures.lock().unwrap().len(), 1);
            assert_eq!(gpu.0.fragment_pipelines.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn shared_renderers_follow_replaced_images_and_drops() {
        let Some(gpu) = test_gpu() else { return };
        let renderer = || Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let (mut a, mut b) = (renderer(), renderer());
        let mut core = kui_core::Core::new();
        let id = core.resources.add_image(1, 1, vec![255; 4]);
        let size = kui_core::Size::new(8., 8.);
        for (width, color) in [
            (1, [255, 0, 0, 255]),
            (2, [0, 255, 0, 255]),
            (2, [0, 0, 255, 255]),
        ] {
            assert!(core.update_image(id, width, 1, color.repeat(width as usize)));
            let mut ui = core.frame(size, 1.);
            ui.image(id, kui_core::NodeSpec::column().size(8., 8.));
            ui.finish();
            let (dl, atlas) = core.output();
            for r in [&mut a, &mut b] {
                let pixels = r.capture(dl, atlas).unwrap();
                assert_eq!(pixels.rgba[..4], color);
            }
        }
        core.remove_image(id);
        core.frame(size, 1.).finish();
        let (dl, atlas) = core.output();
        a.capture(dl, atlas).unwrap();
        core.frame(size, 1.).finish();
        let (dl, atlas) = core.output();
        assert!(dl.dropped_textures.is_empty());
        b.capture(dl, atlas).unwrap();
        assert!(b.texture_binds.is_empty());
    }

    #[test]
    fn skipped_frame_retires_shared_resources_without_another_draw() {
        let Some(gpu) = test_gpu() else { return };
        let mut r = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = kui_core::Core::new();
        let id = core.resources.add_image(1, 1, vec![255; 4]);
        assert!(core.update_image(id, 1, 1, vec![0; 4]));
        let size = kui_core::Size::new(8., 8.);
        let mut ui = core.frame(size, 1.);
        ui.image(id, kui_core::NodeSpec::column().size(8., 8.));
        ui.finish();
        let (dl, atlas) = core.output();
        r.capture(dl, atlas).unwrap();
        assert_eq!(gpu.image_cache().len(), 1);

        core.remove_image(id);
        for _ in 0..4096 {
            let other = core.resources.add_image(1, 1, vec![0; 4]);
            assert!(core.update_image(other, 1, 1, vec![255; 4]));
            core.remove_image(other);
        }
        core.frame(size, 1.).finish();
        let (dl, _) = core.output();
        assert_eq!(dl.dropped_textures.len(), 4097);
        r.retire_removed(dl);
        r.retire_removed(dl);
        assert!(gpu.image_cache().is_empty());
        assert!(r.texture_binds.is_empty());
    }

    #[test]
    fn sprite_clock_updates_only_the_texture_used_by_a_custom_shader() {
        use kui_core::{Core, Drawing, NodeSpec, Size, SpriteBuffer, VertexShader};
        use std::sync::Arc;
        let Some(gpu) = test_gpu() else { return };
        let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut core = Core::new();
        core.set_compact_sprites(true);
        let atlas_sheet = core.resources.add_image(1, 1, vec![255; 4]);
        let textures = [0; 8].map(|_| {
            let id = core.resources.add_image(1, 1, vec![255; 4]);
            assert!(core.update_image(id, 1, 1, vec![255; 4]));
            id
        });
        let frames = [0., 0., 1., 1., 1., 1.];
        let items = [0., 1., 1.];
        let buffer = Arc::new(SpriteBuffer::from_flat(&frames, &items).unwrap());
        let shader = VertexShader::new(
            "fn vertex(v: SpriteVertex, p: array<vec4<f32>,4>) -> SpriteVertex {
            var o = v; o.position.x = v.time; return o;
        }",
        )
        .unwrap();
        let mut render = |time, custom| {
            core.set_time(time);
            let layer = Drawing::record(|pen| {
                pen.sprites_flat(atlas_sheet, &frames, &items.repeat(1024));
                // This ordinary use of the same texture precedes the animated one.
                for id in textures {
                    pen.sprites_flat(id, &frames, &items);
                }
                if custom {
                    pen.buffer(textures[0], buffer.clone(), shader.clone(), [0.; 16]);
                }
            })
            .unwrap();
            let mut ui = core.frame(Size::new(16., 4.), 1.);
            ui.canvas(&[layer], NodeSpec::column().fill());
            ui.finish();
            let (dl, atlas) = core.output();
            let pixels = renderer.capture(dl, atlas).unwrap().rgba;
            if custom {
                assert_eq!(pixels[(16 + time as usize) * 4], 255);
            }
            renderer.image_work.writes
        };
        assert_eq!(render(1., false), 8);
        assert_eq!(render(2., false), 0);
        assert_eq!(render(3., true), 1);
        assert_eq!(render(4., true), 1);
        assert_eq!(render(5., false), 0);
        assert_eq!(render(6., true), 1);
    }

    #[test]
    fn texture_preparation_scales_with_distinct_images() {
        let Some(gpu) = test_gpu() else { return };
        for unique in [1000, 2, 1] {
            let mut core = kui_core::Core::new();
            let images: Vec<_> = (0..unique)
                .map(|_| {
                    let id = core.resources.add_image(1, 1, vec![255; 4]);
                    assert!(core.update_image(id, 1, 1, vec![255; 4]));
                    id
                })
                .collect();
            let mut ui = core.frame(kui_core::Size::new(8., 1000.), 1.);
            for i in 0..1000 {
                ui.image(
                    images[i % unique],
                    kui_core::NodeSpec::column().size(1., 1.),
                );
            }
            ui.finish();
            let (dl, atlas) = core.output();
            assert_eq!(dl.textures.len(), 1000);
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let mut renderer = Renderer::windowless(&gpu, format).unwrap();
            let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
                label: None,
                format,
                dimension: wgpu::TextureDimension::D2,
                size: wgpu::Extent3d {
                    width: 8,
                    height: 1000,
                    depth_or_array_layers: 1,
                },
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                mip_level_count: 1,
                sample_count: 1,
                view_formats: &[],
            });
            let mut samples = Vec::new();
            for i in 0..18 {
                renderer.render_to(dl, atlas, &target).unwrap();
                if i == 0 {
                    assert_eq!(renderer.image_work.writes, unique);
                    assert_eq!(renderer.image_work.uploads, unique);
                    assert_eq!(renderer.image_work.map_locks, 2 * unique);
                }
                if i >= 3 {
                    samples.push(renderer.image_work.prepare.as_micros());
                }
            }
            samples.sort_unstable();
            eprintln!(
                "{unique} images, 1000 draws, median prepare {} us, {:?}",
                samples[7], renderer.image_work
            );
            assert_eq!(renderer.image_work.map_locks, 0);
            assert_eq!(renderer.image_work.writes, 0);
            assert_eq!(renderer.image_work.uploads, 0);
            let frame = renderer.prepare(dl).unwrap();
            assert_eq!(frame.image_reads.len(), unique);
            assert_eq!(frame.image_groups.len(), unique);
            assert_eq!(frame.texture_binds.len(), dl.textures.len());
            for (i, binding) in frame.texture_binds.iter().enumerate() {
                assert_eq!(*binding, Some(i % unique));
            }
            drop(frame);
            let (resized, _) = core.output_for_surface(kui_core::Size::new(12., 1000.));
            renderer.prepare(resized).unwrap();
            assert_eq!(renderer.image_work.writes, unique);
            renderer.prepare(resized).unwrap();
            assert_eq!(renderer.image_work.writes, 0);
        }
    }

    /// The block-at-a-time straightening (backlog C57) is the pixel-at-a-
    /// time one it replaced, exactly: every alpha against every colour,
    /// in blocks that are all opaque, all clear, mixed, and a tail short
    /// of a block, swizzled or not.
    #[test]
    fn straightening_by_the_block_is_straightening_by_the_pixel() {
        fn by_pixel(px: &mut [u8], bgra: bool) {
            for p in px.as_chunks_mut::<4>().0 {
                if bgra {
                    p.swap(0, 2);
                }
                let a = p[3] as u32;
                if a != 0 && a != 255 {
                    for c in &mut p[..3] {
                        *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                    }
                }
            }
        }
        let mut px = Vec::new();
        for a in 0..256u32 {
            for c in 0..256u32 {
                px.extend_from_slice(&[c as u8, (255 - c) as u8, (c * 7) as u8, a as u8]);
            }
        }
        px.extend((0..64).flat_map(|i| [i as u8, 2, 3, 255]));
        px.extend((0..64).flat_map(|i| [i as u8, 2, 3, 0]));
        px.extend((0..7).flat_map(|i| [i as u8, 200, 100, 128]));
        for bgra in [false, true] {
            let (mut want, mut got) = (px.clone(), px.clone());
            by_pixel(&mut want, bgra);
            straighten(&mut got, bgra);
            assert!(want == got, "bgra {bgra}");
        }
        // The word step every other target takes is the one taken here.
        for (i, block) in px.as_chunks::<64>().0.iter().enumerate() {
            for bgra in [false, true] {
                let (mut a, mut b) = (*block, *block);
                assert_eq!(swizzle_block(&mut a, bgra), swizzle_words(&mut b, bgra));
                assert!(a == b, "block {i}, bgra {bgra}");
            }
        }
    }

    /// An opaque window keeps the mode it always had, `Opaque` — also on
    /// a composition swapchain, which lists `Auto` first and would have
    /// presented `DXGI_ALPHA_MODE_UNSPECIFIED` (backlog F126).
    #[test]
    fn an_opaque_window_presents_opaque_wherever_it_can() {
        use wgpu::CompositeAlphaMode as M;
        assert_eq!(opaque_mode(&[M::Opaque]), M::Opaque);
        assert_eq!(opaque_mode(&[M::Opaque, M::PostMultiplied]), M::Opaque);
        assert_eq!(
            opaque_mode(&[
                M::Auto,
                M::Inherit,
                M::Opaque,
                M::PostMultiplied,
                M::PreMultiplied
            ]),
            M::Opaque
        );
        assert_eq!(opaque_mode(&[M::Inherit]), M::Inherit);
    }

    /// One answer for the window's style and the swapchain (backlog
    /// RG150): D3D12 through a visual unless the backend list leaves
    /// D3D12 out or the presentation system names the handle — each
    /// variable read as wgpu reads it.
    #[test]
    fn the_window_and_the_swapchain_are_decided_together() {
        let by = see_through_by_visual_with;
        // Nothing set: kui opens D3D12 alone, through the visual.
        assert!(by(None, None));
        // `WGPU_BACKEND` naming D3D12, alone or in a list, in either
        // spelling and any case, spaces stripped.
        for b in ["dx12", "D3D12", "DX12", "vulkan,dx12", " gl , d3d12 "] {
            assert!(by(Some(b), None), "{b}");
        }
        // Naming only others, or nothing wgpu knows.
        for b in ["vulkan", "gl", "vk,gl", "", "directx", "dx11"] {
            assert!(!by(Some(b), None), "{b}");
        }
        // The presentation system: the handle's swapchain takes no alpha;
        // the visual's, or a value wgpu does not read, leave kui's choice.
        for p in ["hwnd", "Hwnd", "DxgiFromHwnd", "dxgifromhwnd"] {
            assert!(!by(None, Some(p)), "{p}");
            assert!(!by(Some("dx12"), Some(p)), "{p}");
        }
        for p in ["visual", "DxgiFromVisual", "", "nonsense", " hwnd"] {
            assert!(by(None, Some(p)), "{p}");
        }
        // Both must allow it.
        assert!(!by(Some("vulkan"), Some("visual")));
    }

    /// A transparent one takes a mode that composites premultiplied
    /// pixels, and none where only straight alpha or opaque is offered.
    #[test]
    fn a_transparent_window_presents_premultiplied_or_not_at_all() {
        use wgpu::{Backend, CompositeAlphaMode as M};
        // D3D12 through a composition visual.
        let visual = [
            M::Auto,
            M::Inherit,
            M::Opaque,
            M::PostMultiplied,
            M::PreMultiplied,
        ];
        assert_eq!(
            transparent_mode(&visual, Backend::Dx12),
            Some(M::PreMultiplied)
        );
        // D3D12 on the window's handle: opaque only.
        assert_eq!(transparent_mode(&[M::Opaque], Backend::Dx12), None);
        // Metal names its non-opaque layer post-multiplied.
        let metal = [M::Opaque, M::PostMultiplied];
        assert_eq!(
            transparent_mode(&metal, Backend::Metal),
            Some(M::PostMultiplied)
        );
        // Vulkan's post-multiplied is straight alpha: not that.
        assert_eq!(
            transparent_mode(&[M::Opaque, M::PostMultiplied], Backend::Vulkan),
            None
        );
        assert_eq!(
            transparent_mode(&[M::Opaque, M::Inherit], Backend::Vulkan),
            Some(M::Inherit)
        );
    }

    /// The globals are one buffer read by two pipelines whose modules
    /// declare it separately: this crate's `shader.wgsl` for quads, and
    /// `kui_core::fragment::PRELUDE` for every fragment. If the two
    /// declarations drift, a fragment reads the wrong bytes and there is
    /// nothing to catch it at runtime — the buffer is the right size and
    /// the numbers are just wrong. So: same field names, same order, and
    /// the size the Rust struct actually is.
    #[test]
    fn globals_layout_matches() {
        let fields = ["viewport", "atlas_size", "time", "scale", "_pad"];
        let of = |src: &str, name: &str| {
            let start = src
                .find(name)
                .unwrap_or_else(|| panic!("{name} is not declared in\n{src}"));
            let body = &src[start..];
            let end = body.find('}').expect("a closing brace");
            body[..end].to_string()
        };
        let quads = of(kui_core::gpu::SHADER_TEMPLATE, "struct Globals {");
        let frags = of(kui_core::fragment::PRELUDE, "struct KuiGlobals {");
        let read = |body: &str| -> Vec<String> {
            body.lines()
                .filter_map(|l| l.split_once(':'))
                .map(|(name, ty)| format!("{}: {}", name.trim(), ty.trim().trim_end_matches(',')))
                .collect()
        };
        let (a, b) = (read(&quads), read(&frags));
        assert_eq!(a, b, "shader.wgsl and the fragment prelude disagree");
        assert_eq!(
            a.len(),
            fields.len(),
            "a field was added to the globals without this test being told"
        );
        for (row, want) in a.iter().zip(fields) {
            assert!(row.starts_with(want), "expected {want}, got {row}");
        }
        // vec2 + vec2 + f32 + f32 + vec2 = 32 bytes, and a uniform's size
        // must be a multiple of sixteen, which is what `_pad` is for.
        assert_eq!(std::mem::size_of::<Globals>(), 32);
    }

    /// The fragment parameter slot is the other buffer two declarations
    /// read: `FragmentParams` here and `KuiFragmentParams` in the
    /// epilogue. Sixteen floats then the image's rect, 80 bytes.
    #[test]
    fn fragment_params_layout_matches() {
        assert_eq!(std::mem::size_of::<FragmentParams>(), 80);
        assert_eq!(std::mem::offset_of!(FragmentParams, image), 64);
        let epilogue = kui_core::fragment::EPILOGUE;
        assert!(
            epilogue
                .contains("struct KuiFragmentParams { p: array<vec4<f32>, 4>, image: vec4<f32> };"),
            "the epilogue's params struct moved without this test being told"
        );
    }

    /// The bindings the prelude declares at group 0 are this crate's, by
    /// number and kind, since a fragment pipeline binds the quad
    /// pipeline's group 0 layout as it is.
    #[test]
    fn prelude_bindings_match_group_zero() {
        let prelude = kui_core::fragment::PRELUDE;
        for line in [
            "@group(0) @binding(0) var<uniform> kui_globals: KuiGlobals;",
            "@group(0) @binding(1) var kui_atlas: texture_2d<f32>;",
            "@group(0) @binding(2) var kui_sampler: sampler;",
            "@group(0) @binding(3) var kui_sampler_nearest: sampler;",
        ] {
            assert!(prelude.contains(line), "prelude lacks `{line}`");
        }
        let quads = kui_core::gpu::SHADER_TEMPLATE;
        for line in [
            "@group(0) @binding(1) var atlas_tex: texture_2d<f32>;",
            "@group(0) @binding(2) var atlas_smp: sampler;",
            "@group(0) @binding(3) var nearest_smp: sampler;",
        ] {
            assert!(quads.contains(line), "shader.wgsl lacks `{line}`");
        }
    }

    /// Both preprocessed variants of the shader must parse and validate
    /// (pipeline creation would otherwise fail at runtime, in a window).
    #[test]
    fn shader_variants_validate() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        for dual in [false, true] {
            let src = preprocess_shader(dual);
            let module = wgpu::naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("dual={dual}: {}", e.emit_to_string(&src)));
            let caps = if dual {
                Capabilities::DUAL_SOURCE_BLENDING
            } else {
                Capabilities::empty()
            };
            Validator::new(ValidationFlags::all(), caps)
                .validate(&module)
                .unwrap_or_else(|e| panic!("dual={dual}: {e:?}"));
        }
    }

    /// The ground's shader parses and validates, as the pipeline that
    /// draws a window's wallpaper would otherwise fail in a window
    /// (backlog F126).
    #[test]
    fn the_ground_shader_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let module = wgpu::naga::front::wgsl::parse_str(GROUND_SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(GROUND_SHADER)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }

    /// The backdrop blur's shader (backlog F129), every entry point, and
    /// its `Params` the size the Rust struct writes.
    #[test]
    fn the_backdrop_shader_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let src = kui_core::gpu::backdrop::SHADER;
        let module = wgpu::naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        let names: Vec<&str> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        for want in [
            "vs",
            "fs_down",
            "fs_blur_h",
            "fs_blur_v",
            "fs_composite",
            "fs_blit",
        ] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
        let params = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("Params")
            .1;
        let wgpu::naga::TypeInner::Struct { span, .. } = params.inner else {
            panic!("Params is a struct");
        };
        assert_eq!(span as usize, std::mem::size_of::<backdrop::Params>());
    }

    /// The line `report_faults` says, built without the heap (RG31): the
    /// code, the address and the module's UTF-16 path decoded, and for a
    /// fault that escaped a window callback the code it escaped as.
    #[test]
    fn a_fault_line_names_the_code_the_address_and_the_module() {
        let path: Vec<u16> = r"C:\Windows\System32\nvoglv64.dll".encode_utf16().collect();
        let line = FaultLine::new(0xC000_0005, 0x7ff6_1234, Some(&path), None);
        assert_eq!(
            std::str::from_utf8(line.bytes()).unwrap(),
            "kui: fault 0xc0000005 at 0x7ff61234 in C:\\Windows\\System32\\nvoglv64.dll\n"
        );
        let line = FaultLine::new(0xC000_0005, 0x10, None, Some(0xC000_041D));
        assert_eq!(
            std::str::from_utf8(line.bytes()).unwrap(),
            "kui: fault 0xc0000005 at 0x10 in no module (jit or freed code), \
             escaped from a window callback as 0xc000041d\n"
        );
        // A path that is not UTF-16 is said, not refused.
        let line = FaultLine::new(0xC000_001D, 0x20, Some(&[0x44, 0xD800, 0x45]), None);
        assert_eq!(
            std::str::from_utf8(line.bytes()).unwrap(),
            "kui: fault 0xc000001d at 0x20 in D\u{FFFD}E\n"
        );
    }

    /// A line longer than its stack buffer is cut, between characters,
    /// and still ends in its newline.
    #[test]
    fn a_fault_line_too_long_is_cut_at_a_character() {
        let path: Vec<u16> = "é".repeat(1000).encode_utf16().collect();
        let line = FaultLine::new(0xC000_00FD, 0x30, Some(&path), Some(0xC000_041D));
        let text = std::str::from_utf8(line.bytes()).expect("cut at a character");
        assert!(text.ends_with("é\n"), "{text:?}");
        assert!(text.len() <= 640 && text.len() >= 638, "{}", text.len());
        assert!(text.starts_with("kui: fault 0xc00000fd at 0x30 in é"));
    }
}
