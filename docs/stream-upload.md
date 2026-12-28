# Uploading changing 1080p frames

W21 follows the [streaming image measurements](adr/0025-the-image-is-the-canvas.md).
The [benchmark](../crates/kui-wgpu/benches/stream_upload.rs) isolates the
`Queue::write_texture` call used by [upload_image](../crates/kui-wgpu/src/lib.rs).
It keeps a 1920 × 1080 RGBA8 texture alive, cycles through five seeded frames
of 8,294,400 bytes each and checks the entire texture by readback outside
the timed intervals. The default mode isolates transfers. A second mode
queues uploads and full-screen draws. Neither presents to a display.

## Reproduce

Choose one backend per invocation. The benchmark checks the adapter's
actual backend and fails if the selection did not take effect.

```sh
export CARGO_PROFILE_BENCH_DEBUG=0
WGPU_BACKEND=metal cargo bench --locked -p kui-wgpu --bench stream_upload
WGPU_BACKEND=vulkan cargo bench --locked -p kui-wgpu --bench stream_upload
# On macOS with a Vulkan loader and MoltenVK, add --features wgpu/vulkan-portability.
```

On Windows with PowerShell use `$env:WGPU_BACKEND = "dx12"` before the
same Cargo command. Repeat with `"vulkan"` on the same device. Record the
adapter, driver, OS and power mode, and run with other builds stopped.

## Reading the results

Each pair uses the same source frame. The order alternates. Discard the
first 32 pairs and keep 256. Both paths copy into an application buffer,
then time staging, submission and waiting separately. The control stages
a second ordinary memory copy and submits an empty queue. The benchmark
reports the difference in staging plus submission **within each pair**.
The wait is elapsed host time until completion, including driver work.
It is not a GPU timestamp. Waiting after every submission prevents work
from spilling into the next sample but removes overlap between frames.

If the paired overhead persists, repeat with `KUI_REUSE=1`. This replaces
the control with a mapped buffer reused after each drain. Staging includes
copying and unmapping. Submission includes encoding the buffer-to-texture
copy, submitting and requesting a fresh mapping. The wait includes the
mapping callback. This models one upload at a time. An application that
queues several frames would need to handle buffers still in flight.

## Overlapping uploads and draws

Set `KUI_OVERLAP=1` to compare reusable staging against `write_texture`
with up to three frames in flight. Each frame copies to the app buffer,
uploads to the retained texture and draws a full-screen triangle into one
of three RGBA8 targets. Both paths wait for the corresponding submission
before reusing a slot. The mapped path also remaps the slot's buffer.
After draining each block, the benchmark reads all three final targets
and compares every channel against the expected frame. A mismatch fails
the run. `KUI_CHECK=1` runs six draws per path to exercise slot reuse and
verify the pixels without reporting timings.

The timed mode discards two warm-up pairs, then alternates which path
runs first across 16 pairs of 120 frames per path. Readback and setup are
outside the timer. Block time includes the final drain. Divide by 120 for
the sustained cost per frame. The median and p95 summarize **block means**,
so they cannot show individual frame stalls. The paired delta subtracts
the reusable block mean from the `write_texture` block mean.

Each path uses 24,883,200 bytes of output pixels plus an 8,294,400-byte
source texture. The reusable path adds three staging buffers totalling
24,883,200 bytes (23.73 MiB). The five CPU frames and the app copy are
shared. During warm-up, after submitting the first three draws of each
path and before explicitly waiting, the benchmark samples wgpu's allocated
and reserved bytes where supported. These are snapshots of the device
allocator. They can include cached blocks, miss transient allocations and
exclude driver allocations. An unavailable report does not mean zero.
Record peak process and GPU memory separately when comparing hardware.

### Same-GPU comparison on Windows

Use a development build only for a functional check. The benchmark
prints whether debug assertions are enabled. Confirm the build profile
separately before recording timings.
The MSVC runtime and the GPU's native drivers must be present. In a new
PowerShell session, with the binary named `stream_upload.exe`, run

```powershell
$env:KUI_CHECK = "1"
foreach ($backend in "vulkan", "dx12") {
    $env:WGPU_BACKEND = $backend
    .\stream_upload.exe
    if ($LASTEXITCODE) { throw "$backend readback failed" }
}
```

For measurements use the optimized build below. Stop competing builds
and adapter probes first. Confirm that adapter name, vendor and device
IDs refer to the same physical GPU. Exclude software adapters and check
the system's GPU assignment on machines with multiple identical GPUs.

```powershell
$env:KUI_CHECK = "0"
$env:KUI_OVERLAP = "1"
$env:CARGO_PROFILE_BENCH_DEBUG = "0"
foreach ($backend in "vulkan", "dx12", "dx12", "vulkan") {
    $env:WGPU_BACKEND = $backend
    cargo bench --locked -p kui-wgpu --bench stream_upload
    if ($LASTEXITCODE) { throw "$backend benchmark failed" }
}
```

Repeat with `KUI_OVERLAP=0` and `KUI_REUSE=1` for the isolated staging
comparison. Record the driver, power mode and readback result for each run.

## Apple M3 Pro · 2026-12-28

Development checkout based on `57a82bd3`, macOS 27.2.1, AC power, Rust
1.100.1 and wgpu 30.0.2. Both paths used the same optimized binary with
Vulkan portability enabled. Vulkan here means MoltenVK 1.4.2 over Metal.
Each comparison ran in the order Metal, Vulkan, Vulkan, Metal, Metal,
Vulkan. All readbacks matched. The project's builds were stopped for
these runs. Other workspace tasks were active, so the numbers describe
this machine under that load.

Times in microseconds are medians of three run medians. The last column
is the range of the three paired medians for `write_texture` minus the
control named in that pair, excluding app copy and waiting.

| Backend | Comparison | Path | App copy | Staging | Submit | Wait | Extra staging + submit |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| Metal | Plain copy | Copy + empty submit | 237 | 181 | 10 | 50 | |
| Metal | Plain copy | `write_texture` | 211 | 852 | 14 | 765 | 620–648 |
| Metal | Reuse | Mapped buffer | 171 | 164 | 23 | 312 | |
| Metal | Reuse | `write_texture` | 173 | 775 | 7 | 403 | 583–594 |
| MoltenVK | Plain copy | Copy + empty submit | 181 | 172 | 7 | 54 | |
| MoltenVK | Plain copy | `write_texture` | 179 | 170 | 29 | 332 | 19–26 |
| MoltenVK | Reuse | Mapped buffer | 173 | 163 | 25 | 304 | |
| MoltenVK | Reuse | `write_texture` | 173 | 166 | 22 | 304 | 0.3–2.4 |

On Metal the mapped buffer saved about 0.59 ms per upload in staging
and submission. On MoltenVK the paired difference was small compared
with run-to-run variation. Compare paths within a pair only. Even the
Metal wait on the same API changed substantially between comparisons.

A separate development build on the same M3 Pro passed the short Metal
overlap check. The last three targets of each six-draw block matched
their source frames. Metal returned no allocator report for either path.
No overlap timings were collected during the concurrent builds.

Keep the renderer unchanged pending hardware Vulkan and DX12 runs.
Before choosing a production path, check sustained frame times with
overlapping draws and account for the memory cost of each in-flight
buffer (about 7.9 MiB at this resolution).
