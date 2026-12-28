//! W21. Run with WGPU_BACKEND=metal, vulkan or dx12:
//! cargo bench --locked -p kui-wgpu --bench stream_upload
//! On macOS, add --features wgpu/vulkan-portability for MoltenVK.
//!
//! Isolate upload_image's write_texture on a warm, retained texture.
//! Hold the app-side copy constant. Alternate the order of the upload and
//! a plain memcpy followed by an empty submission. Drain each submission
//! separately so waiting for the last transfer cannot inflate the next
//! write. The drain is wall time, not a GPU timestamp.
//! Set KUI_REUSE=1 to replace the control with one reusable staging
//! buffer. Include encoding and remapping in its submission cost.
//! KUI_OVERLAP=1 compares three queued uploads and draws per ring.
//! KUI_CHECK=1 runs just the short overlap readback check.

use kui_wgpu::Gpu;
use std::hint::black_box;
use std::time::{Duration, Instant};

const SIZE: wgpu::Extent3d = wgpu::Extent3d {
    width: 1920,
    height: 1080,
    depth_or_array_layers: 1,
};
const ROW: u32 = SIZE.width * 4;
const BYTES: usize = (ROW * SIZE.height) as usize;
const LAYOUT: wgpu::TexelCopyBufferLayout = wgpu::TexelCopyBufferLayout {
    offset: 0,
    bytes_per_row: Some(ROW),
    rows_per_image: Some(SIZE.height),
};

fn drain(gpu: &Gpu) {
    wait(gpu, None);
}

fn wait(gpu: &Gpu, submission_index: Option<wgpu::SubmissionIndex>) {
    gpu.device()
        .poll(wgpu::PollType::Wait {
            submission_index,
            timeout: Some(Duration::from_secs(10)),
        })
        .expect("device wait failed");
}

fn verify(gpu: &Gpu, texture: &wgpu::Texture, expected: &[u8]) {
    let read = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some("verify"),
        size: BYTES as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: LAYOUT,
        },
        SIZE,
    );
    gpu.queue().submit([encoder.finish()]);
    read.slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    drain(gpu);
    assert!(
        &*read.slice(..).get_mapped_range().unwrap() == expected,
        "wrong pixels"
    );
}

fn report(label: &str, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    println!(
        "{label:27} {:8.1} {:8.1}",
        (samples[n / 2] + samples[(n - 1) / 2]) / 2.,
        samples[(n * 95).div_ceil(100) - 1]
    );
}

fn main() {
    let requested = std::env::var("WGPU_BACKEND").expect("choose metal, vulkan or dx12");
    let gpu = pollster::block_on(Gpu::windowless()).expect("open requested GPU");
    let info = gpu.adapter().get_info();
    assert_eq!(
        format!("{:?}", info.backend).to_lowercase(),
        requested,
        "wrong backend"
    );
    println!(
        "{:?} {} {:?} {} {}",
        info.backend, info.name, info.device_type, info.driver, info.driver_info
    );
    println!(
        "vendor={:04x} device={:04x} debug_assertions={}",
        info.vendor,
        info.device,
        cfg!(debug_assertions)
    );
    let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("stream"),
        size: SIZE,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut seed = 73_u32;
    let frames: Vec<_> = (0..5)
        .map(|_| {
            (0..BYTES)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let check = std::env::var("KUI_CHECK").as_deref() == Ok("1");
    if check || std::env::var("KUI_OVERLAP").as_deref() == Ok("1") {
        overlap(&gpu, &texture, &frames, check);
        return;
    }
    let mut app = vec![0u8; BYTES];
    let reuse = std::env::var("KUI_REUSE").is_ok_and(|s| s == "1");
    let staging = reuse.then(|| staging_buffer(gpu.device()));
    let control = if reuse { "reusable" } else { "copy + empty" };
    let mut dest = vec![0u8; if reuse { 0 } else { BYTES }];
    let mut pairs = Vec::with_capacity(256);
    for i in 0..288 {
        let frame = &frames[i % frames.len()];
        let mut pair = [[0.; 4]; 2];
        for mode in [i % 2, 1 - i % 2] {
            let buffer = staging.as_ref().filter(|_| mode == 0);
            let begin = Instant::now();
            app.copy_from_slice(black_box(frame));
            let ready = Instant::now();
            if let Some(buf) = buffer {
                buf.get_mapped_range_mut(..).unwrap().copy_from_slice(&app);
                buf.unmap();
            } else if mode == 0 {
                dest.copy_from_slice(&app);
                black_box(&dest);
            } else {
                gpu.queue()
                    .write_texture(texture.as_image_copy(), &app, LAYOUT, SIZE);
            }
            let staged = Instant::now();
            if let Some(buf) = buffer {
                let mut enc = gpu.device().create_command_encoder(&Default::default());
                enc.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: buf,
                        layout: LAYOUT,
                    },
                    texture.as_image_copy(),
                    SIZE,
                );
                gpu.queue().submit([enc.finish()]);
                buf.slice(..)
                    .map_async(wgpu::MapMode::Write, |r| r.unwrap());
            } else {
                gpu.queue().submit([]);
            }
            let submitted = Instant::now();
            drain(&gpu);
            let done = Instant::now();
            pair[mode] = [
                ready - begin,
                staged - ready,
                submitted - staged,
                done - submitted,
            ]
            .map(|d| d.as_secs_f64() * 1e6);
            // Check each path when it wrote first, so a stale frame
            // cannot pass because the other path wrote identical bytes.
            if matches!(i, 30 | 31 | 160 | 161 | 286 | 287)
                && (mode == 1 && !reuse || reuse && mode == i % 2)
            {
                verify(&gpu, &texture, frame);
            }
        }
        if i >= 32 {
            pairs.push(pair);
        }
    }
    println!(
        "1920x1080 RGBA8, {} pairs, microseconds: median / p95",
        pairs.len()
    );
    for (idx, name) in ["app copy", "stage", "submit", "drain"].iter().enumerate() {
        for (mode, path) in [control, "write_texture"].iter().enumerate() {
            report(
                &format!("{path} {name}"),
                pairs.iter().map(|p| p[mode][idx]).collect(),
            );
        }
        report(
            &format!("paired delta {name}"),
            pairs.iter().map(|p| p[1][idx] - p[0][idx]).collect(),
        );
    }
    report(
        "paired delta stage+submit",
        pairs
            .iter()
            .map(|p| p[1][1] + p[1][2] - p[0][1] - p[0][2])
            .collect(),
    );
}

fn staging_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("reusable upload"),
        size: BYTES as u64,
        usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: true,
    })
}

fn memory(gpu: &Gpu, label: &str) {
    match gpu.device().generate_allocator_report() {
        Some(r) => println!(
            "{label} allocated={} reserved={} bytes",
            r.total_allocated_bytes, r.total_reserved_bytes
        ),
        None => println!("{label} allocator report unavailable"),
    }
}

// Draw a full-screen triangle without filtering or blending. Every channel
// of every output pixel should match the input, even with frames queued.
fn overlap(gpu: &Gpu, source: &wgpu::Texture, frames: &[Vec<u8>], check: bool) {
    const DEPTH: usize = 3;
    let device = gpu.device();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("stream check"),
        source: wgpu::ShaderSource::Wgsl(
            r#"
            @group(0) @binding(0) var frame: texture_2d<f32>;
            @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
                let vertices = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
                return vec4f(vertices[i], 0, 1);
            }
            @fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
                return textureLoad(frame, vec2i(p.xy), 0);
            }
        "#
            .into(),
        ),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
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
            targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
        }),
        primitive: Default::default(),
        multisample: Default::default(),
        depth_stencil: None,
        multiview_mask: None,
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&source.create_view(&Default::default())),
        }],
    });
    let targets = std::array::from_fn::<_, DEPTH, _>(|_| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("drawn frame"),
            size: SIZE,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    });
    let views = targets
        .each_ref()
        .map(|t| t.create_view(&Default::default()));
    let mut app = vec![0u8; BYTES];
    let mut samples = Vec::new();
    println!(
        "1920x1080 RGBA8 queued={DEPTH} reusable ring={} bytes",
        BYTES * DEPTH
    );
    for pair in 0..if check { 1 } else { 18 } {
        let count = if pair < 2 { 6 } else { 120 };
        let mut times = [0.; 2];
        for mode in [pair % 2, 1 - pair % 2] {
            let reuse = mode == 0;
            let label = if reuse { "reusable" } else { "write_texture" };
            let ring =
                reuse.then(|| std::array::from_fn::<_, DEPTH, _>(|_| staging_buffer(device)));
            let mut pending = [const { None }; DEPTH];
            // Poison the source before each block so a skipped transfer
            // cannot pass by reading the previous path's final frame.
            app.fill(0);
            gpu.queue()
                .write_texture(source.as_image_copy(), &app, LAYOUT, SIZE);
            gpu.queue().submit([]);
            drain(gpu);
            let start = Instant::now();
            for i in 0..count {
                let slot = i % DEPTH;
                if pending[slot].is_some() {
                    wait(gpu, pending[slot].take());
                }
                app.copy_from_slice(black_box(&frames[(pair + i) % frames.len()]));
                let mut encoder = device.create_command_encoder(&Default::default());
                if let Some(bufs) = &ring {
                    let buf = &bufs[slot];
                    buf.get_mapped_range_mut(..).unwrap().copy_from_slice(&app);
                    buf.unmap();
                    encoder.copy_buffer_to_texture(
                        wgpu::TexelCopyBufferInfo {
                            buffer: buf,
                            layout: LAYOUT,
                        },
                        source.as_image_copy(),
                        SIZE,
                    );
                } else {
                    gpu.queue()
                        .write_texture(source.as_image_copy(), &app, LAYOUT, SIZE);
                }
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &views[slot],
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations::default(),
                        })],
                        ..Default::default()
                    });
                    pass.set_pipeline(&pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.draw(0..3, 0..1);
                }
                pending[slot] = Some(gpu.queue().submit([encoder.finish()]));
                if let Some(bufs) = &ring {
                    bufs[slot]
                        .slice(..)
                        .map_async(wgpu::MapMode::Write, |r| r.unwrap());
                }
                if pair == 0 && i + 1 == DEPTH {
                    memory(gpu, label);
                }
            }
            drain(gpu);
            times[mode] = start.elapsed().as_secs_f64() * 1e6 / count as f64;
            for (slot, target) in targets.iter().enumerate() {
                verify(
                    gpu,
                    target,
                    &frames[(pair + count - DEPTH + slot) % frames.len()],
                );
            }
        }
        if pair >= 2 {
            samples.push(times);
        }
    }
    println!("overlap readbacks matched");
    if !check {
        println!("16 pairs of 120 draws, us/frame, block means: median / p95");
        report("reusable", samples.iter().map(|p| p[0]).collect());
        report("write_texture", samples.iter().map(|p| p[1]).collect());
        report(
            "paired delta",
            samples.iter().map(|p| p[1] - p[0]).collect(),
        );
    }
}
