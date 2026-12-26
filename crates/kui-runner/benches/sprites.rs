//! cargo bench --locked -p kui-runner --bench sprites
//! Real Lua Solar Shift frames. No surface, presentation or display clock.
//! Measure GPU pass latency separately from uninstrumented throughput.
use kui_core::{
    Core, Drawing, Extension, ImageId, Instance, NodeSpec, OriginId, Size, SpriteFrame,
    SpriteInstance, Vec2,
};
use kui_lua::LuaExtension;
use kui_runner::app;
use kui_wgpu::{Gpu, Renderer};
use std::{io::Write, time::Instant};

const WARM: u32 = 60;
const FRAMES: u32 = 240;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

async fn open() -> Result<Gpu, Box<dyn std::error::Error>> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = instance.request_adapter(&Default::default()).await?;
    let info = adapter.get_info();
    println!(
        "{} {:?}, 1920 x 1200, {FRAMES} frames per sample",
        info.name, info.backend
    );
    if !adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        return Err("adapter has no GPU timestamp queries".into());
    }
    let mut features = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::DUAL_SOURCE_BLENDING;
    if info.backend == wgpu::Backend::Metal {
        features |= wgpu::Features::MAPPABLE_PRIMARY_BUFFERS;
    }
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            required_features: features & adapter.features(),
            ..Default::default()
        })
        .await?;
    Ok(Gpu::from_parts(instance, adapter, device, queue))
}

fn game(n: usize, mode: &str) -> LuaExtension {
    let source = include_str!("../../../examples/lua/apps/solar-shift/main.lua");
    let script = LuaExtension::from_source_with("solar-shift", source, |lua| {
        app::install_web(lua, "Solar Shift", "dev.kui.solar", "1")?;
        let kui: mlua::Table = lua.globals().get("kui")?;
        kui.set("args", ["--bench", &n.to_string(), "10000", mode])?;
        let fs: mlua::Table = kui.get("fs")?;
        fs.set(
            "try_read",
            lua.create_function(|lua, path: String| {
                assert_eq!(path, "sprites.png");
                Ok((
                    true,
                    lua.create_string(include_bytes!(
                        "../../../examples/lua/apps/solar-shift/sprites.png"
                    ))?,
                ))
            })?,
        )
    })
    .unwrap();
    app::initialize(&script).unwrap();
    script
}

fn drain(gpu: &Gpu) {
    gpu.device()
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
}

struct PassTime {
    start_ms: f64,
    duration_ms: f64,
}

// Each frame owns two slots. Resolve and map the entire run just once,
// outside both timing loops, so reads never serialize the animation.
fn read_times(gpu: &Gpu, queries: &wgpu::QuerySet) -> Vec<PassTime> {
    let device = gpu.device();
    let size = u64::from(FRAMES) * 16;
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    use wgpu::BufferUsages as U;
    let resolved = buffer(U::QUERY_RESOLVE | U::COPY_SRC);
    let read = buffer(U::MAP_READ | U::COPY_DST);
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.resolve_query_set(queries, 0..FRAMES * 2, &resolved, 0);
    encoder.copy_buffer_to_buffer(&resolved, 0, &read, 0, size);
    gpu.queue().submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
    drain(gpu);
    let ms = f64::from(gpu.queue().get_timestamp_period()) / 1e6;
    let data = read.slice(..).get_mapped_range().unwrap();
    let origin = u64::from_ne_bytes(data[..8].try_into().unwrap());
    data.as_chunks::<16>()
        .0
        .iter()
        .map(|pair| {
            let start = u64::from_ne_bytes(pair[..8].try_into().unwrap());
            let end = u64::from_ne_bytes(pair[8..].try_into().unwrap());
            assert!(
                start > 0 && end > start && end != u64::MAX,
                "invalid timestamps {start}..{end}"
            );
            PassTime {
                start_ms: (i128::from(start) - i128::from(origin)) as f64 * ms,
                duration_ms: (end - start) as f64 * ms,
            }
        })
        .collect()
}

struct Sample {
    fps: f64,
    passes: Vec<PassTime>,
}

// Isolate renderer costs. All cases advance the clock and stream fresh
// placements from the same PNG. Hidden sprites miss the canvas but remain
// inside the render target, so viewport clipping alone cannot skip them.
struct Stress {
    sheet: ImageId,
    images: Vec<ImageId>,
    visible: usize,
}

impl Stress {
    fn new(core: &mut Core, mode: &str, n: usize) -> Self {
        let pixels = kui_native::decode_image(include_bytes!(
            "../../../examples/lua/apps/solar-shift/sprites.png"
        ))
        .unwrap();
        let sheet = core
            .resources
            .add_image(pixels.width, pixels.height, pixels.rgba);
        let (unique, visible) = match mode {
            "mixed100" => (100, n),
            "mixed1000" => (1000, n),
            "hidden99" => (0, n / 100),
            "hidden100" => (0, 0),
            _ => unreachable!(),
        };
        let images = (0..unique)
            .map(|_| {
                let id = core.resources.add_image(1, 1, vec![255; 4]);
                assert!(core.update_image(id, 1, 1, vec![255; 4]));
                id
            })
            .collect();
        Self {
            sheet,
            images,
            visible,
        }
    }

    fn frame(&self, ui: &mut kui_core::Ui<'_>, n: usize, tick: u32) {
        let frames = [0, 1, 2].map(|i| SpriteFrame {
            src: [24 * i, 0, 24, 16],
            size: Size::new(12., 8.),
        });
        let items = (0..n)
            .map(|i| {
                let x = (i as u32 * 13 + tick) % 380;
                let y = (i as u32 * 17) % 390;
                SpriteInstance {
                    position: Vec2::new(
                        x as f32 + if i < self.visible { 0. } else { 440. },
                        y as f32,
                    ),
                    frame: (i as u32 + tick / 12) % 3,
                }
            })
            .collect::<Vec<_>>();
        let layer = Drawing::record(|pen| pen.sprites(self.sheet, frames, items)).unwrap();
        ui.canvas(
            &[layer],
            NodeSpec::column()
                .size(400., 400.)
                .bg(kui_core::Color::hex(0x101010ff)),
        );
        if !self.images.is_empty() {
            // 1000 distinct draws in both mixed cases.
            for row in 0..10 {
                ui.open(NodeSpec::row().size(400., 4.));
                for col in 0..100 {
                    ui.image(
                        self.images[(row * 100 + col) % self.images.len()],
                        NodeSpec::column().size(4., 4.).role(kui_core::Role::None),
                    );
                }
                ui.close();
            }
        }
    }
}

fn sample(
    gpu: &Gpu,
    n: usize,
    mode: &str,
    timed: bool,
    serial: bool,
    check: &mut Option<Vec<u8>>,
) -> Sample {
    let mut script = matches!(mode, "gpu" | "bulk").then(|| game(n, mode));
    let mut renderer = Renderer::windowless(gpu, FORMAT).unwrap();
    let mut core = Core::new_in(&kui_core::Session::with_fonts(
        "en-US",
        [
            include_bytes!("../../kui-cli/assets/fonts/NotoSansMono-Regular.ttf").to_vec(),
            include_bytes!("../../kui-cli/assets/fonts/NotoSans-Bold.ttf").to_vec(),
        ],
    ));
    core.set_subpixel_text(renderer.subpixel_text());
    core.set_compact_sprites(true);
    let stress = script.is_none().then(|| Stress::new(&mut core, mode, n));
    let device = gpu.device();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Solar Shift"),
        size: wgpu::Extent3d {
            width: 1920,
            height: 1200,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let queries = timed.then(|| {
        device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: FRAMES * 2,
        })
    });
    let mut previous = None;
    let mut start = Instant::now();
    for tick in 0..WARM + FRAMES {
        if tick == WARM {
            drain(gpu);
            start = Instant::now();
        }
        core.set_time(f64::from(tick + 1) / 120.);
        let mut ui = core.frame(Size::new(960., 600.), 2.);
        ui.set_origin(OriginId(1));
        if let Some(scene) = &stress {
            scene.frame(&mut ui, n, tick);
        } else {
            script
                .as_mut()
                .unwrap()
                .view(&Instance::root(), &mut ui)
                .unwrap();
        }
        ui.finish();
        let (dl, atlas) = core.output();
        if tick == WARM - 2 && stress.is_none() {
            previous = Some(dl.sprite_draws[0].draw.buffer.clone());
        }
        if tick == WARM - 1 {
            assert_eq!(dl.viewport, Size::new(1920., 1200.));
            if let Some(scene) = &stress {
                assert_eq!(
                    dl.textures.len(),
                    if scene.images.is_empty() { 0 } else { 1000 }
                );
                let unique: std::collections::HashSet<_> =
                    dl.textures.iter().map(|texture| texture.id).collect();
                assert_eq!(unique.len(), scene.images.len());
                assert_eq!(dl.sprite_draws.len(), usize::from(scene.visible > 0));
                if let Some(batch) = dl.sprite_draws.first() {
                    assert_eq!(batch.draw.buffer.instances().len(), n);
                }
                let pixels = renderer.capture(dl, atlas).unwrap().rgba;
                core.set_compact_sprites(false);
                let mut ui = core.frame(Size::new(960., 600.), 2.);
                scene.frame(&mut ui, n, tick);
                ui.finish();
                let (dl, atlas) = core.output();
                let reference = renderer.capture(dl, atlas).unwrap();
                assert!(pixels == reference.rgba, "{mode} differs from image quads");
                core.set_compact_sprites(true);
                continue;
            }
            assert_eq!(dl.sprite_draws.len(), 1);
            let buffer = &dl.sprite_draws[0].draw.buffer;
            assert_eq!(buffer.instances().len(), n);
            let old = previous.take().unwrap();
            assert_eq!(std::sync::Arc::ptr_eq(&old, buffer), mode == "gpu");
            if mode == "bulk" {
                assert_ne!(old.instances()[0].position, buffer.instances()[0].position);
            }
            let pixels = renderer.capture(dl, atlas).unwrap().rgba;
            if let Some(expected) = check {
                assert!(pixels == *expected, "bulk and GPU renders differ");
            } else {
                *check = Some(pixels);
            }
            continue;
        }
        let stamps = queries.as_ref().filter(|_| tick >= WARM).map(|query_set| {
            let index = (tick - WARM) * 2;
            wgpu::RenderPassTimestampWrites {
                query_set,
                beginning_of_pass_write_index: Some(index),
                end_of_pass_write_index: Some(index + 1),
            }
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        renderer
            .render_into_with_timestamps(
                dl,
                atlas,
                &mut encoder,
                &view,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                stamps,
            )
            .unwrap();
        renderer.submit(encoder.finish());
        if serial {
            drain(gpu);
        }
    }
    drain(gpu);
    let fps = f64::from(FRAMES) / start.elapsed().as_secs_f64();
    let warnings = core.take_warnings();
    assert!(warnings.is_empty(), "{:?}", warnings.first());
    let passes = queries.map(|q| read_times(gpu, &q)).unwrap_or_default();
    // Each sample creates a fresh session with new image IDs. No next
    // frame can deliver that session's resource retirements to this GPU.
    renderer.trim_capture_cache(&Default::default());
    Sample { fps, passes }
}

fn stats(values: &[f64]) -> (f64, f64) {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    (
        (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.,
        sorted[(n * 95).div_ceil(100) - 1],
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let gpu = pollster::block_on(open())?;
    let rounds: usize = std::env::var("KUI_RUNS").map_or(Ok(3), |r| r.parse())?;
    assert!(rounds > 0);
    let filter = std::env::var("KUI_SPRITE_CASE").ok();
    let serial = std::env::var("KUI_SPRITE_SERIAL").as_deref() == Ok("1");
    if serial {
        println!("Serial mode: waiting for GPU completion after each submission");
    }
    let dir = std::env::var_os("KUI_SPRITE_RESULTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sprite-gpu")
        });
    std::fs::create_dir_all(&dir)?;
    let mut out = std::fs::File::create(dir.join("uncapped.csv"))?;
    writeln!(
        out,
        "sprites,mode,run,frame,gpu_ms,run_fps,gpu_start_ms,timed_fps,serial"
    )?;
    let mut matched = false;
    for (n, modes) in [
        (1024, ["mixed100", "mixed1000"]),
        (100000, ["hidden99", "hidden100"]),
        (50000, ["bulk", "gpu"]),
        (100000, ["bulk", "gpu"]),
    ] {
        let mut check = None;
        let mut results = [(vec![], vec![]), (vec![], vec![])];
        for run in 0..rounds {
            for j in 0..2 {
                let idx = (run + j) % 2;
                let mode = modes[idx];
                if filter.as_ref().is_some_and(|f| *f != format!("{n}/{mode}")) {
                    continue;
                }
                matched = true;
                let plain = sample(&gpu, n, mode, false, serial, &mut check);
                let timed = sample(&gpu, n, mode, true, serial, &mut check);
                let durations: Vec<_> = timed.passes.iter().map(|p| p.duration_ms).collect();
                let (median, p95) = stats(&durations);
                let overlaps = timed
                    .passes
                    .windows(2)
                    .filter(|p| p[1].start_ms < p[0].start_ms + p[0].duration_ms)
                    .count();
                println!(
                    "{n} {mode} run {}  GPU {median:.3}/{p95:.3} ms p50/p95  {:.1} FPS ({:.1} timed), {overlaps}/{} adjacent passes overlap",
                    run + 1,
                    plain.fps,
                    timed.fps,
                    FRAMES - 1
                );
                for (i, pass) in timed.passes.iter().enumerate() {
                    writeln!(
                        out,
                        "{n},{mode},{},{},{:.6},{:.3},{:.6},{:.3},{serial}",
                        run + 1,
                        i + WARM as usize + 1,
                        pass.duration_ms,
                        plain.fps,
                        pass.start_ms,
                        timed.fps
                    )?;
                }
                results[idx].0.extend(durations);
                results[idx].1.push(plain.fps);
            }
        }
        for ((times, rates), mode) in results.iter().zip(modes) {
            if times.is_empty() {
                continue;
            }
            let (median, p95) = stats(times);
            let fps = stats(rates).0;
            println!(
                "{n} {mode} pooled GPU {median:.3}/{p95:.3} ms p50/p95, median {fps:.1} FPS ({:.3} ms/frame)",
                1000. / fps
            );
        }
    }
    if !matched {
        return Err("unknown KUI_SPRITE_CASE, expected count/mode such as 100000/gpu".into());
    }
    Ok(())
}
