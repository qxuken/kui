//! Native renderer for Kui display lists on Direct3D 11.
//! The immediate context and its resources have a single owner.
#![cfg(windows)]
use kui_core::{
    atlas::GlyphAtlas,
    display::{DisplayList, QuadKind},
    gpu::{self, Globals, Instance},
};
use std::{collections::HashMap, mem::size_of, ptr};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_FAIL, E_INVALIDARG, HANDLE, HMODULE, HWND, RECT, WAIT_OBJECT_0,
        },
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
            Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
        },
        System::Threading::WaitForSingleObject,
    },
    core::{Error, Interface, Result, s},
};

#[cfg(not(kui_runtime_hlsl))]
macro_rules! shader {
    ($group:literal, $entry:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $group, "_", $entry, ".cso"))
    };
}
#[cfg(kui_runtime_hlsl)]
macro_rules! shader {
    ($group:literal, $entry:literal) => {
        &crate::fragment::bytecode(
            include_str!(concat!(env!("OUT_DIR"), "/", $group, ".hlsl")),
            env!(concat!("KUI_HLSL_", $group, "_", $entry)),
            $entry.starts_with("vs"),
        )?
    };
}
mod effects;
mod fragment;
mod hlsl;
use gpu::backdrop;
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const SAMPLE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};
const FLAGS: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;

fn created<T>(o: Option<T>) -> Result<T> {
    o.ok_or_else(|| Error::from_hresult(E_FAIL))
}
fn check(valid: bool) -> Result<()> {
    if valid {
        Ok(())
    } else {
        Err(Error::from_hresult(E_INVALIDARG))
    }
}

struct Texture {
    tex: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    dimensions: [u32; 2],
    rev: u64,
}
impl Texture {
    fn new(dev: &ID3D11Device, dimensions: [u32; 2], pixels: &[u8], rev: u64) -> Result<Self> {
        let [w, h] = dimensions;
        validate_pixels(w, h, pixels)?;
        let desc = texture_desc(w, h, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_BIND_SHADER_RESOURCE);
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: w * 4,
            ..Default::default()
        };
        let (mut tex, mut view) = (None, None);
        // SAFETY: a single subresource backed by w*h RGBA pixels through the call.
        unsafe {
            dev.CreateTexture2D(&desc, Some(&data), Some(&mut tex))?;
            let tex = created(tex)?;
            dev.CreateShaderResourceView(&tex, None, Some(&mut view))?;
            Ok(Self {
                tex,
                view: created(view)?,
                dimensions,
                rev,
            })
        }
    }
}
fn validate_pixels(w: u32, h: u32, data: &[u8]) -> Result<()> {
    check(
        (1..=16384).contains(&w)
            && (1..=16384).contains(&h)
            && data.len() == w as usize * h as usize * 4,
    )
}
fn texture_desc(
    w: u32,
    h: u32,
    format: DXGI_FORMAT,
    bind: D3D11_BIND_FLAG,
) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: SAMPLE,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    }
}
fn target(dev: &ID3D11Device, tex: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
    let mut view = None;
    unsafe {
        dev.CreateRenderTargetView(tex, None, Some(&mut view))?;
    }
    created(view)
}
fn buffer(dev: &ID3D11Device, n: usize, kind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
    let mut buf = None;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: n
            .try_into()
            .map_err(|_| Error::from_hresult(E_INVALIDARG))?,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: kind.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    unsafe {
        dev.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    created(buf)
}

fn vertex_shader(dev: &ID3D11Device, code: &[u8]) -> Result<ID3D11VertexShader> {
    let mut shader = None;
    unsafe {
        dev.CreateVertexShader(code, None, Some(&mut shader))?;
    }
    created(shader)
}
fn pixel_shader(dev: &ID3D11Device, code: &[u8]) -> Result<ID3D11PixelShader> {
    let mut shader = None;
    unsafe {
        dev.CreatePixelShader(code, None, Some(&mut shader))?;
    }
    created(shader)
}
fn sampler(device: &ID3D11Device, filter: D3D11_FILTER) -> Result<ID3D11SamplerState> {
    let mut sampler = None;
    unsafe {
        device.CreateSamplerState(
            &D3D11_SAMPLER_DESC {
                Filter: filter,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            },
            Some(&mut sampler),
        )?;
    }
    created(sampler)
}
fn viewport(ctx: &ID3D11DeviceContext, size: [f32; 2], offset: [f32; 2], clip: [u32; 4]) {
    let [x, y, w, h] = clip;
    unsafe {
        ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: offset[0],
            TopLeftY: offset[1],
            Width: size[0],
            Height: size[1],
            MaxDepth: 1.,
            ..Default::default()
        }]));
        ctx.RSSetScissorRects(Some(&[RECT {
            left: x as i32,
            top: y as i32,
            right: (x + w) as i32,
            bottom: (y + h) as i32,
        }]));
    }
}
fn upload<T: bytemuck::Pod>(
    ctx: &ID3D11DeviceContext,
    buf: &ID3D11Buffer,
    value: &T,
) -> Result<()> {
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: callers allocate one T in a dynamic constant buffer.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut map))?;
        map.pData.cast::<T>().write(*value);
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

/// A submitted staging copy. Finish with the renderer that issued it.
pub struct PendingCapture {
    device: ID3D11Device,
    staging: ID3D11Texture2D,
    width: u32,
    height: u32,
}

/// A single device and its immediate context. Use one per session.
pub struct Renderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    globals: ID3D11Buffer,
    vertices: Option<(ID3D11Buffer, usize)>,
    atlas: Option<(u64, Texture)>,
    images: HashMap<u64, Texture>,
    groups: effects::Groups,
    blurs: Vec<backdrop::Blur>,
    blur: Option<effects::Blur>,
    fragments: Option<fragment::Fragments>,
    adapter: String,
}

impl Renderer {
    /// Open the first DXGI hardware adapter with feature level 11.0.
    pub fn new() -> Result<Self> {
        // SAFETY: each DXGI adapter is retained until creation has returned.
        unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory1()?;
            for i in 0.. {
                let adapter = factory.EnumAdapters1(i)?;
                let info = adapter.GetDesc1()?;
                if info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let (mut dev, mut ctx) = (None, None);
                if D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut dev),
                    None,
                    Some(&mut ctx),
                )
                .is_err()
                {
                    continue;
                }
                let name = &info.Description;
                let name = String::from_utf16_lossy(
                    &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())],
                );
                return Self::pipeline(created(dev)?, created(ctx)?, factory, name);
            }
        }
        Err(Error::from_hresult(E_FAIL))
    }

    fn pipeline(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        factory: IDXGIFactory2,
        adapter: String,
    ) -> Result<Self> {
        let (mut vs, mut ps, mut layout, mut blend, mut raster) = (None, None, None, None, None);
        let attrs =
            gpu::INSTANCE_ATTRIBUTES.map(|(location, n, offset)| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("LOC"),
                SemanticIndex: location,
                Format: if n == 2 {
                    DXGI_FORMAT_R32G32_FLOAT
                } else {
                    DXGI_FORMAT_R32G32B32A32_FLOAT
                },
                InputSlot: 0,
                AlignedByteOffset: offset as u32,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
            });
        let mut blending = D3D11_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC1_COLOR,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC1_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let vertex: &[u8] = shader!("quads", "vs_main");
        let pixel: &[u8] = shader!("quads", "fs_main");
        // SAFETY: the shaders are generated from the same instance layout and
        // WGSL used in kui-core. All descriptors live through creation.
        unsafe {
            device.CreateVertexShader(vertex, None, Some(&mut vs))?;
            device.CreatePixelShader(pixel, None, Some(&mut ps))?;
            device.CreateInputLayout(&attrs, vertex, Some(&mut layout))?;
            device.CreateBlendState(&blending, Some(&mut blend))?;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
        }
        let linear = sampler(&device, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT)?;
        let globals = buffer(&device, size_of::<Globals>(), D3D11_BIND_CONSTANT_BUFFER)?;
        Ok(Self {
            device,
            context,
            factory,
            vs: created(vs)?,
            ps: created(ps)?,
            layout: created(layout)?,
            sampler: linear,
            blend: created(blend)?,
            raster: created(raster)?,
            globals,
            vertices: None,
            atlas: None,
            images: HashMap::new(),
            groups: Default::default(),
            blurs: Vec::new(),
            blur: None,
            fragments: None,
            adapter,
        })
    }
    /// Adapter description, for diagnostics.
    pub fn adapter(&self) -> &str {
        &self.adapter
    }

    /// Whether every draw has a D3D11 pipeline and the required side tables.
    /// Persistent sprites use wgpu's vertex pipeline. Their ordinary quad
    /// markers intentionally have zero area and cannot stand in for a draw.
    /// Shader compilation and hardware allocation may still fail at draw time.
    pub fn supports(dl: &DisplayList) -> bool {
        dl.sprite_draws.is_empty()
            && dl.fragments.len() == dl.fragment_sources.len()
            && dl.textures.len() == dl.texture_pixels.len()
    }

    /// Release session resources even when the window that observed their
    /// removal is hidden and will never submit this list.
    pub fn retire_removed(&mut self, dl: &DisplayList) {
        for id in &dl.dropped_textures {
            self.images.remove(&id.to_ffi());
        }
        if let Some(f) = &mut self.fragments {
            f.retire_removed(dl);
        }
    }

    fn sync(&mut self, a: &GlyphAtlas, dl: &DisplayList) -> Result<()> {
        self.retire_removed(dl);
        let dim = [a.size; 2];
        if self.atlas.as_ref().is_some_and(|(id, _)| *id != a.id()) {
            self.images.clear();
        }
        match &mut self.atlas {
            Some((id, t)) if *id == a.id() && t.dimensions == dim => {
                if t.rev != a.rev {
                    validate_pixels(a.size, a.size, &a.pixels)?;
                    // Only trust a dirty rect if this renderer owns all atlas uploads.
                    // A capture or alternate renderer may have consumed intervening edits.
                    unsafe {
                        self.context.UpdateSubresource(
                            &t.tex,
                            0,
                            None,
                            a.pixels.as_ptr().cast(),
                            a.size * 4,
                            0,
                        );
                    }
                    t.rev = a.rev;
                }
            }
            _ => self.atlas = Some((a.id(), Texture::new(&self.device, dim, &a.pixels, a.rev)?)),
        }
        check(dl.textures.len() == dl.texture_pixels.len())?;
        for (draw, px) in dl.textures.iter().zip(&dl.texture_pixels) {
            let id = draw.id.to_ffi();
            let dim = [px.width, px.height];
            if !self
                .images
                .get(&id)
                .is_some_and(|t| t.rev == px.rev as u64 && t.dimensions == dim)
            {
                self.images.insert(
                    id,
                    Texture::new(&self.device, dim, &px.rgba, px.rev as u64)?,
                );
            }
        }
        Ok(())
    }
    fn draw(
        &mut self,
        rt: &ID3D11RenderTargetView,
        dl: &DisplayList,
        atlas: &GlyphAtlas,
        clear: [f32; 4],
        ground: Option<&(effects::Ground, [f32; 4])>,
    ) -> Result<()> {
        // Both presentation and capture can retry the same list on wgpu.
        check(Self::supports(dl))?;
        self.sync(atlas, dl)?;
        let n = dl.quads.len();
        let ctx = &self.context;
        let size = [dl.viewport.w, dl.viewport.h];
        let (w, h) = (size[0].round() as u32, size[1].round() as u32);
        let scissor = [0, 0, w, h];
        let mut grouped = false;
        self.blurs.clear();
        for (i, q) in dl.quads.iter().enumerate() {
            match q.kind {
                QuadKind::GroupBegin => grouped = true,
                QuadKind::Backdrop => {
                    if let Some(plan) = backdrop::plan(i as u32, q, dl.clip_of(q), w, h) {
                        self.blurs.push(plan);
                    }
                }
                _ => {}
            }
        }
        self.groups.prepare(&self.device, dl, grouped)?;
        effects::Blur::fit(&mut self.blur, &self.device, &self.blurs, (w, h))?;
        if !dl.fragments.is_empty() && self.fragments.is_none() {
            self.fragments = Some(fragment::Fragments::new(&self.device)?);
        }
        if let Some(f) = &mut self.fragments {
            f.prepare(&self.device, dl)?;
        }
        unsafe {
            ctx.ClearRenderTargetView(rt, &clear);
            ctx.RSSetState(&self.raster);
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        if let Some((ground, uv)) = ground {
            viewport(ctx, size, [0.; 2], scissor);
            unsafe {
                ctx.OMSetRenderTargets(Some(&[Some(rt.clone())]), None);
            }
            ground.draw(ctx, *uv)?;
            unsafe {
                ctx.OMSetRenderTargets(None, None);
            }
        }
        if n == 0 {
            return Ok(());
        }
        if self.vertices.as_ref().is_none_or(|(_, cap)| *cap < n) {
            let cap = n
                .max(64)
                .checked_next_power_of_two()
                .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
            let len = cap
                .checked_mul(gpu::INSTANCE_STRIDE)
                .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
            self.vertices = Some((buffer(&self.device, len, D3D11_BIND_VERTEX_BUFFER)?, cap));
        }
        let (vbo, _) = self.vertices.as_ref().unwrap();
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();

        // SAFETY: the buffer holds n complete instances. Build in normal
        // memory before writing once to the write-combined mapping.
        unsafe {
            ctx.Map(vbo, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut map))?;
            let dst = map.pData.cast::<Instance>();
            let mut depth = 0usize;
            let mut closing = self.groups.plans.iter();
            for (i, q) in dl.quads.iter().enumerate() {
                let mut instance = gpu::instance_of(q, &dl.clips, &dl.textures);
                if grouped {
                    if q.kind == QuadKind::GroupBegin {
                        depth += 1;
                    }
                    if q.kind == QuadKind::GroupEnd {
                        depth = depth.saturating_sub(1);
                        if let Some(p) = closing.next() {
                            let [x, y] = p.offset();
                            instance.uv = [x, y, 0., 0.];
                        }
                    }
                    // LCD masks need grayscale coverage inside RGBA groups.
                    if depth > 0 {
                        instance.params[3] = 1.;
                    }
                }
                dst.add(i).write(instance);
            }
            ctx.Unmap(vbo, 0);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(vbo.clone())),
                Some(&(gpu::INSTANCE_STRIDE as u32)),
                Some(&0),
            );
        }
        for t in self.groups.targets.iter().flatten() {
            unsafe {
                ctx.ClearRenderTargetView(&t.rt, &[0.; 4]);
            }
        }
        // The planner emits each picture before its parent. Opposite
        // depths have separate targets so no draw samples its destination.
        for (i, p) in self.groups.plans.iter().enumerate() {
            if p.w == 0 || p.h == 0 {
                continue;
            }
            let t = self.groups.targets[p.tex()].as_ref().unwrap();
            self.begin(&t.rt);
            viewport(ctx, size, p.offset(), [p.at.0, p.at.1, p.w, p.h]);
            self.span(dl, p.begin + 1..p.end, i)?;
        }
        let mut start = 0;
        let n = n as u32;
        for b in &self.blurs {
            if start < b.quad {
                self.begin(rt);
                viewport(ctx, size, [0.; 2], scissor);
                self.span(dl, start..b.quad, self.groups.plans.len())?;
            }
            self.blur.as_ref().unwrap().draw(ctx, rt, b, size)?;
            start = b.quad + 1;
        }
        if start < n {
            self.begin(rt);
            viewport(ctx, size, [0.; 2], scissor);
            self.span(dl, start..n, self.groups.plans.len())?;
        }
        unsafe {
            ctx.PSSetShaderResources(1, Some(&[None, None]));
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    fn begin(&self, rt: &ID3D11RenderTargetView) {
        unsafe {
            self.context.PSSetShaderResources(1, Some(&[None]));
            self.context
                .OMSetRenderTargets(Some(&[Some(rt.clone())]), None);
            self.context.IASetInputLayout(&self.layout);
            self.context.VSSetShader(&self.vs, None);
        }
    }
    fn span(&self, dl: &DisplayList, range: std::ops::Range<u32>, parent: usize) -> Result<()> {
        let mut start = range.start;
        if !self.groups.plans.is_empty() {
            let children = self.groups.kids.get(parent);
            let first = children.partition_point(|&i| self.groups.plans[i as usize].begin < start);
            for &i in &children[first..] {
                let p = &self.groups.plans[i as usize];
                if p.end >= range.end {
                    break;
                }
                self.runs(dl, start, p.begin)?;
                if p.w > 0 && p.h > 0 {
                    let target = self.groups.targets[p.tex()].as_ref().unwrap();
                    self.batch(
                        dl,
                        p.end..p.end + 1,
                        &target.view,
                        [target.size.0, target.size.1],
                        None,
                    )?;
                }
                start = p.end + 1;
            }
        }
        self.runs(dl, start, range.end)
    }

    fn runs(&self, dl: &DisplayList, mut start: u32, stop: u32) -> Result<()> {
        let atlas = &self.atlas.as_ref().unwrap().1;
        while start < stop {
            let q = &dl.quads[start as usize];
            let mut end = start + 1;
            let mut fragment = None;
            let image = match q.kind {
                QuadKind::Fragment => {
                    let f = dl
                        .fragments
                        .get(q.uv[0] as usize)
                        .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
                    fragment = Some(f);
                    match f.image {
                        kui_core::FragmentImage::Texture { index, .. } => Some(index),
                        _ => None,
                    }
                }
                QuadKind::Texture => Some(q.uv[0]),
                _ => {
                    if dl.fragments.is_empty() && dl.textures.is_empty() {
                        end = stop;
                    }
                    while end < stop
                        && !matches!(
                            dl.quads[end as usize].kind,
                            QuadKind::Texture | QuadKind::Fragment
                        )
                    {
                        end += 1;
                    }
                    None
                }
            };
            let t = if let Some(i) = image {
                let t = dl
                    .textures
                    .get(i as usize)
                    .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
                if fragment.is_none() {
                    while end < stop {
                        let next = &dl.quads[end as usize];
                        if next.kind != QuadKind::Texture
                            || dl
                                .textures
                                .get(next.uv[0] as usize)
                                .is_none_or(|n| n.id != t.id)
                        {
                            break;
                        }
                        end += 1;
                    }
                }
                self.images
                    .get(&t.id.to_ffi())
                    .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?
            } else {
                atlas
            };
            self.batch(dl, start..end, &t.view, t.dimensions, fragment)?;
            start = end;
        }
        Ok(())
    }

    fn batch(
        &self,
        dl: &DisplayList,
        range: std::ops::Range<u32>,
        view: &ID3D11ShaderResourceView,
        dimensions: [u32; 2],
        draw: Option<&kui_core::FragmentDraw>,
    ) -> Result<()> {
        let ctx = &self.context;
        let globals = Globals {
            viewport: [dl.viewport.w, dl.viewport.h],
            atlas_size: dimensions.map(|d| d as f32),
            time: dl.time,
            scale: dl.scale,
            _pad: [0.; 2],
        };
        upload(ctx, &self.globals, &globals)?;
        let (shader, blend) = if let Some(f) = draw {
            let shaders = self.fragments.as_ref().unwrap();
            let params = fragment::Params {
                values: f.params,
                image: f.image.uv().map(|x| x as f32),
            };
            upload(ctx, &shaders.constants, &params)?;
            unsafe {
                ctx.PSSetConstantBuffers(1, Some(&[Some(shaders.constants.clone())]));
                ctx.PSSetSamplers(1, Some(&[Some(shaders.nearest.clone())]));
            }
            (shaders.shader(f.id.to_ffi()), &shaders.blend)
        } else {
            (&self.ps, &self.blend)
        };
        // SAFETY: the range is a subset of the uploaded instance list.
        unsafe {
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.globals.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.globals.clone())]));
            ctx.PSSetShaderResources(1, Some(&[Some(view.clone())]));
            ctx.OMSetBlendState(blend, None, u32::MAX);
            ctx.PSSetShader(shader, None);
            ctx.DrawInstanced(6, range.end - range.start, 0, range.start);
        }
        Ok(())
    }

    /// Read straight RGBA at the display list's physical dimensions.
    pub fn capture(
        &mut self,
        dl: &DisplayList,
        atlas: &GlyphAtlas,
        clear: [f32; 4],
    ) -> Result<Vec<u8>> {
        let pending = self.capture_begin(dl, atlas, clear)?;
        self.finish_capture(pending)
    }

    /// Submit a readback while leaving the atlas edits pending for presentation.
    pub fn capture_begin(
        &mut self,
        dl: &DisplayList,
        atlas: &GlyphAtlas,
        clear: [f32; 4],
    ) -> Result<PendingCapture> {
        let (w, h) = (dl.viewport.w.round() as u32, dl.viewport.h.round() as u32);
        check((1..=16384).contains(&w) && (1..=16384).contains(&h))?;
        // A capture device can skip the frame that retires a resource,
        // or outlive the core that owned it. Bound caches to this drawing.
        if !self.images.is_empty() {
            let used: std::collections::HashSet<_> =
                dl.textures.iter().map(|t| t.id.to_ffi()).collect();
            self.images.retain(|id, _| used.contains(id));
        }
        if let Some(f) = &mut self.fragments {
            f.trim(dl);
        }
        let mut desc = texture_desc(w, h, FORMAT, D3D11_BIND_RENDER_TARGET);
        let mut dst = None;
        unsafe {
            self.device.CreateTexture2D(&desc, None, Some(&mut dst))?;
        }
        let dst = created(dst)?;
        self.draw(&target(&self.device, &dst)?, dl, atlas, clear, None)?;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.BindFlags = 0;
        let mut staging = None;
        // SAFETY: both resources have the same size, format and sample count.
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = created(staging)?;
            self.context.CopyResource(&staging, &dst);
            self.context.Flush();
            Ok(PendingCapture {
                device: self.device.clone(),
                staging,
                width: w,
                height: h,
            })
        }
    }

    /// Wait for a submitted frame and return its straight RGBA pixels.
    pub fn finish_capture(&mut self, pending: PendingCapture) -> Result<Vec<u8>> {
        let PendingCapture {
            device,
            staging,
            width: w,
            height: h,
        } = pending;
        check(device == self.device)?;
        let mut out = vec![0u8; (w * h * 4) as usize];
        // SAFETY: dimensions came from our staging descriptor. Use the
        // device row pitch only for the duration of this mapping.
        unsafe {
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for (y, line) in out.chunks_exact_mut(4 * w as usize).enumerate() {
                ptr::copy_nonoverlapping(
                    map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                    line.as_mut_ptr(),
                    line.len(),
                );
            }
            self.context.Unmap(&staging, 0);
        }
        for p in out.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
            let a = u32::from(p[3]);
            if a > 0 && a < 255 {
                for v in &mut p[..3] {
                    *v = ((u32::from(*v) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Ok(out)
    }

    /// # Safety
    /// The caller owns a valid HWND and must retain it until this surface is dropped.
    pub unsafe fn surface(&self, window: HWND, w: u32, h: u32) -> Result<Surface> {
        // SAFETY: forwarded HWND lifetime contract.
        unsafe { self.surface_with_options(window, w, h, false, 1) }
    }

    /// Prefer a DirectComposition visual for all windows. `alpha` controls
    /// whether the desktop can show through the rendered content.
    ///
    /// # Safety
    /// The caller must keep the HWND alive until this surface is dropped.
    pub unsafe fn surface_with_options(
        &self,
        window: HWND,
        w: u32,
        h: u32,
        alpha: bool,
        latency: u32,
    ) -> Result<Surface> {
        let (w, h) = (w.max(1), h.max(1));
        let latency = latency.clamp(1, 15);
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: FORMAT,
            SampleDesc: SAMPLE,
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: latency + 1,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: FLAGS.0 as u32,
            ..Default::default()
        };
        // SAFETY: see caller contract. The swapchain owns the configured queue.
        unsafe {
            // On Windows 11 the first run of animation can stall the
            // latency handle for several refreshes, even on a composition
            // chain with IGNORE alpha. Keep the premultiplied path and
            // make opaque frames opaque at clear time instead.
            let compose = || -> Result<_> {
                let chain: IDXGISwapChain2 = self
                    .factory
                    .CreateSwapChainForComposition(&self.device, &desc, None)?
                    .cast()?;
                let dxgi: IDXGIDevice = self.device.cast()?;
                let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
                let target = comp.CreateTargetForHwnd(window, true)?;
                let visual = comp.CreateVisual()?;
                visual.SetContent(&chain)?;
                target.SetRoot(&visual)?;
                comp.Commit()?;
                Ok((chain, (target, comp)))
            };
            let (chain, composition) = match compose() {
                Ok((chain, visual)) => (chain, Some(visual)),
                Err(err) if alpha => return Err(err),
                // Opaque windows retain a redirection surface and can
                // still use an HWND chain if a visual cannot be attached.
                Err(_) => {
                    let hwnd_desc = DXGI_SWAP_CHAIN_DESC1 {
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                        ..desc
                    };
                    let chain = self
                        .factory
                        .CreateSwapChainForHwnd(&self.device, window, &hwnd_desc, None, None)?
                        .cast()?;
                    self.factory
                        .MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER)?;
                    (chain, None)
                }
            };
            chain.SetMaximumFrameLatency(latency)?;
            let wait = chain.GetFrameLatencyWaitableObject();
            check(!wait.is_invalid())?;
            Ok(Surface {
                chain,
                window,
                output: None,
                refreshed: false,
                wait,
                size: [w, h],
                alpha,
                held: 0,
                slots: Slots::Original,
                atlas: None,
                ground: None,
                composition,
                device: self.device.clone(),
            })
        }
    }

    // GetContainingOutput is unavailable on composition swapchains. The
    // display can also belong to a different adapter than the D3D device.
    fn output(&self, monitor: HMONITOR) -> Result<IDXGIOutput> {
        // SAFETY: DXGI owns the adapter and output interfaces during enumeration.
        unsafe {
            // The swapchain still belongs to the original factory, but
            // its adapter snapshot may predate a dock or an external GPU.
            let factory = if self.factory.IsCurrent().as_bool() {
                self.factory.clone()
            } else {
                CreateDXGIFactory1::<IDXGIFactory2>()?
            };
            for i in 0.. {
                let adapter = factory.EnumAdapters1(i)?;
                let mut j = 0;
                while let Ok(output) = adapter.EnumOutputs(j) {
                    if let Ok(desc) = output.GetDesc()
                        && desc.AttachedToDesktop.as_bool()
                        && desc.Monitor == monitor
                    {
                        return Ok(output);
                    }
                    j += 1;
                }
            }
        }
        Err(Error::from_hresult(E_FAIL))
    }
}

#[derive(PartialEq)]
enum Slots {
    Original,
    Overlap,
    Reserved,
}

/// A flip swapchain with a waitable frame slot. Present with the renderer that created it.
pub struct Surface {
    chain: IDXGISwapChain2,
    window: HWND,
    output: Option<(HMONITOR, IDXGIOutput)>,
    refreshed: bool,
    device: ID3D11Device,
    wait: HANDLE,
    size: [u32; 2],
    alpha: bool,
    held: u8,
    slots: Slots,
    atlas: Option<(u64, Texture)>,
    ground: Option<(effects::Ground, [f32; 4])>,
    composition: Option<(IDCompositionTarget, IDCompositionDevice)>,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.wait);
        }
    }
}
impl Surface {
    /// Whether this surface currently permits a second outstanding present.
    pub fn animation_overlap(&self) -> bool {
        self.slots == Slots::Overlap
    }

    /// Allow two outstanding presents on a composition chain during a
    /// display-paced animation. The swapchain keeps its original buffers.
    /// Restore the one-slot default before resuming slot-based pacing.
    pub fn set_animation_overlap(&mut self, enabled: bool) -> Result<()> {
        // Lowering DXGI's limit again doesn't retract an already-issued
        // slot. Repeated transitions can leave light frames queued a full
        // refresh behind. Raise the limit once and hold the spare slot
        // ourselves whenever we go back to one outstanding present.
        if enabled {
            if self.slots == Slots::Original {
                check(self.composition.is_some())?;
                // SAFETY: the surface owns a waitable swapchain for its lifetime.
                unsafe {
                    check(self.chain.GetMaximumFrameLatency()? == 1)?;
                    self.chain.SetMaximumFrameLatency(2)?;
                }
            }
            self.slots = Slots::Overlap;
        } else if self.slots == Slots::Overlap {
            self.slots = Slots::Reserved;
        }
        Ok(())
    }

    /// Install the wallpaper used for emulated system backdrops.
    pub fn set_ground(&mut self, pixels: &[u8], w: u32, h: u32) -> Result<()> {
        self.ground = Some((
            effects::Ground::new(&self.device, pixels, [w, h])?,
            [0., 0., 1., 1.],
        ));
        Ok(())
    }
    /// Select the part of the wallpaper covered by this window.
    pub fn set_ground_uv(&mut self, uv: [f32; 4]) {
        if let Some(g) = &mut self.ground {
            g.1 = uv;
        }
    }
    /// Reserve one presentation slot. No swapchain buffer is held across resize.
    pub fn wait(&mut self) -> Result<()> {
        while self.held < 1 + u8::from(self.slots == Slots::Reserved) {
            if unsafe { WaitForSingleObject(self.wait, 1000) } != WAIT_OBJECT_0 {
                return Err(Error::from_hresult(E_FAIL));
            }
            self.held += 1;
        }
        Ok(())
    }

    /// Pace the next composition frame from the window's display. On success
    /// the next present still acquires a slot, but doesn't queue another vsync.
    /// On failure the caller can use the ordinary slot-based schedule.
    pub fn wait_for_refresh(&mut self, renderer: &Renderer) -> Result<()> {
        check(self.device == renderer.device && self.composition.is_some())?;
        // SAFETY: the HWND is retained under the surface creation contract.
        let monitor = unsafe { MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST) };
        if self.output.as_ref().is_none_or(|(id, _)| *id != monitor) {
            self.output = Some((monitor, renderer.output(monitor)?));
        }
        let (_, output) = self.output.as_ref().unwrap();
        // SAFETY: the cached COM reference keeps this output alive.
        if let Err(e) = unsafe { output.WaitForVBlank() } {
            self.output = None;
            return Err(e);
        }
        self.refreshed = true;
        Ok(())
    }
    /// Submit one frame. The optional early wait is consumed by this present.
    pub fn present(
        &mut self,
        r: &mut Renderer,
        dl: &DisplayList,
        atlas: &mut GlyphAtlas,
        mut clear: [f32; 4],
    ) -> Result<()> {
        check(self.device == r.device)?;
        let refreshed = std::mem::take(&mut self.refreshed);
        let dim = [dl.viewport.w.round() as u32, dl.viewport.h.round() as u32];
        if dim.contains(&0) {
            return Ok(());
        }
        if self.size != dim {
            unsafe {
                r.context.OMSetRenderTargets(None, None);
                self.chain
                    .ResizeBuffers(0, dim[0], dim[1], DXGI_FORMAT_UNKNOWN, FLAGS)?;
            }
            self.size = dim;
        }
        self.wait()?;
        let frame: ID3D11Texture2D = unsafe { self.chain.GetBuffer(0)? };
        let view = target(&r.device, &frame)?;
        if !self.alpha {
            clear[3] = 1.;
        }
        // Each window has its own glyph page. Images, shaders and transient
        // pass resources belong to the session's immediate context.
        std::mem::swap(&mut self.atlas, &mut r.atlas);
        let result = r.draw(&view, dl, atlas, clear, self.ground.as_ref());
        std::mem::swap(&mut self.atlas, &mut r.atlas);
        result?;
        unsafe {
            self.chain
                .Present(u32::from(!refreshed), DXGI_PRESENT(0))
                .ok()?;
        }
        self.held -= 1;
        atlas.mark_uploaded();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
    use windows::core::w;

    #[test]
    fn persistent_sprites_require_the_wgpu_fallback() {
        use kui_core::{Core, Drawing, NodeSpec, Size, SpriteBuffer};
        let mut core = Core::new();
        let image = core.resources.add_image(1, 1, vec![255; 4]);
        let buffer = SpriteBuffer::from_flat(&[0., 0., 1., 1., 4., 4.], &[0., 0., 0.]).unwrap();
        let drawing = Drawing::record(|p| {
            p.buffer(image, buffer.into(), Default::default(), [0.; 16]);
        })
        .unwrap();
        let mut ui = core.frame(Size::new(8., 8.), 1.);
        ui.canvas(&[drawing], NodeSpec::row().fill());
        ui.finish();
        let (dl, _) = core.drawn();
        assert_eq!(dl.sprite_draws.len(), 1);
        assert!(!Renderer::supports(dl));
        assert!(Renderer::supports(&DisplayList::default()));
    }

    #[test]
    fn hidden_window_retires_shared_resources_without_presenting() -> Result<()> {
        if std::env::var_os("KUI_REQUIRE_GPU").is_none() {
            return Ok(());
        }
        use kui_core::{Core, NodeSpec, Size};
        let mut renderer = Renderer::new()?;
        let mut main = Core::new();
        let mut hidden = Core::new_in(main.session());
        let image = main.resources.add_image(1, 1, vec![0; 4]);
        assert!(main.update_image(image, 1, 1, vec![255; 4]));
        let shader = main.add_fragment(
            "fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> { return params[0]; }"
        ).unwrap();
        let size = Size::new(64., 64.);
        let mut ui = main.frame(size, 1.);
        ui.image(image, NodeSpec::row().size(16., 16.));
        ui.fragment(shader, &[1.; 4], NodeSpec::row().size(16., 16.));
        ui.finish();
        let (dl, atlas) = main.drawn();
        renderer.capture(dl, atlas, [0.; 4])?;
        assert!(!renderer.images.is_empty());
        assert!(!renderer.fragments.as_ref().unwrap().is_empty());
        main.remove_image(image);
        main.remove_fragment(shader);
        hidden.frame(size, 1.).finish();
        renderer.retire_removed(hidden.drawn().0);
        drop(hidden);
        assert!(renderer.images.is_empty());
        assert!(renderer.fragments.as_ref().unwrap().is_empty());
        Ok(())
    }

    /// Exercise the default opaque path on a real HWND. The long frame-slot
    /// wait depends on display and driver, so check the chain that avoids it.
    #[test]
    fn opaque_window_uses_composition_with_one_waitable_slot() -> Result<()> {
        let mut renderer = match Renderer::new() {
            Ok(renderer) => renderer,
            Err(e) if std::env::var_os("KUI_REQUIRE_GPU").is_some() => return Err(e),
            Err(e) => {
                eprintln!("Skipping D3D11 surface test: {e}");
                return Ok(());
            }
        };
        struct Window(HWND);
        impl Drop for Window {
            fn drop(&mut self) {
                // SAFETY: owned by the test and destroyed on the creating thread.
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        // SAFETY: a hidden system-class window, kept alive until after
        // its swapchain is released. The chain owns the queried interfaces.
        unsafe {
            let window = Window(CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                None,
                None,
            )?);
            let mut surface = renderer.surface(window.0, 64, 64)?;
            let desc = surface.chain.GetDesc1()?;
            assert!(surface.composition.is_some());
            assert_eq!(desc.SwapEffect, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL);
            assert_eq!(desc.AlphaMode, DXGI_ALPHA_MODE_PREMULTIPLIED);
            assert_eq!(desc.BufferCount, 2);
            assert_eq!(surface.chain.GetMaximumFrameLatency()?, 1);
            assert!(!surface.wait.is_invalid());

            // A display tick releases the event loop, without consuming
            // the slot or changing the sync interval of later frames.
            if std::env::var_os("KUI_REQUIRE_GPU").is_some() {
                let mut list = DisplayList {
                    viewport: kui_core::Size::new(64., 64.),
                    ..Default::default()
                };
                let mut atlas = GlyphAtlas::new();
                surface.wait_for_refresh(&renderer)?;
                assert!(surface.refreshed && surface.held == 0);
                surface.wait()?;
                assert!(surface.refreshed && surface.held == 1);
                surface.present(&mut renderer, &list, &mut atlas, [0.; 4])?;
                assert!(!surface.refreshed && surface.held == 0);
                surface.present(&mut renderer, &list, &mut atlas, [0.; 4])?;
                for width in [96., 48., 64.] {
                    surface.set_animation_overlap(true)?;
                    assert!(surface.animation_overlap());
                    list.viewport.w = width;
                    surface.wait_for_refresh(&renderer)?;
                    surface.present(&mut renderer, &list, &mut atlas, [0.; 4])?;
                    assert_eq!(surface.held, 0);
                    surface.set_animation_overlap(false)?;
                    assert!(!surface.animation_overlap());
                    surface.wait()?;
                    surface.wait()?;
                    assert_eq!(surface.held, 2);
                    surface.present(&mut renderer, &list, &mut atlas, [0.; 4])?;
                    assert_eq!(surface.held, 1);
                    assert_eq!(surface.chain.GetDesc1()?.BufferCount, 2);
                }
            }

            // The first surface owns the composition target. A second
            // attachment cannot acquire it. Only opaque content may
            // fall back to an HWND chain which ignores alpha.
            assert!(
                renderer
                    .surface_with_options(window.0, 64, 64, true, 1)
                    .is_err()
            );
            let mut fallback = renderer.surface(window.0, 64, 64)?;
            assert!(fallback.composition.is_none());
            assert!(fallback.set_animation_overlap(true).is_err());
            assert!(fallback.wait_for_refresh(&renderer).is_err());
            assert!(!fallback.refreshed);
            assert_eq!(fallback.chain.GetDesc1()?.AlphaMode, DXGI_ALPHA_MODE_IGNORE);
        }
        Ok(())
    }
}
