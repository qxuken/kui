//! Compile a registered WGSL fragment once per device and handle.
use super::*;
use kui_core::fragment;
use std::{ffi::CString, sync::Arc};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::core::PCSTR;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Params {
    pub values: [f32; 16],
    pub image: [f32; 4],
}

pub(super) struct Fragments {
    pub constants: ID3D11Buffer,
    pub blend: ID3D11BlendState,
    pub nearest: ID3D11SamplerState,
    cache: HashMap<u64, (Arc<str>, ID3D11PixelShader)>,
}

impl Fragments {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let mut desc = D3D11_BLEND_DESC::default();
        desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let mut blend = None;
        unsafe {
            device.CreateBlendState(&desc, Some(&mut blend))?;
        }
        Ok(Self {
            constants: buffer(device, size_of::<Params>(), D3D11_BIND_CONSTANT_BUFFER)?,
            blend: created(blend)?,
            nearest: sampler(device, D3D11_FILTER_MIN_MAG_MIP_POINT)?,
            cache: HashMap::new(),
        })
    }

    pub fn retire_removed(&mut self, dl: &DisplayList) {
        for id in &dl.dropped_fragments {
            self.cache.remove(&id.to_ffi());
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn prepare(&mut self, device: &ID3D11Device, dl: &DisplayList) -> Result<()> {
        check(dl.fragments.len() == dl.fragment_sources.len())?;
        for (draw, source) in dl.fragments.iter().zip(&dl.fragment_sources) {
            let id = draw.id.to_ffi();
            if self
                .cache
                .get(&id)
                .is_some_and(|(s, _)| Arc::ptr_eq(s, source) || s == source)
            {
                continue;
            }
            let shader = compile(device, source)?;
            self.cache.insert(id, (source.clone(), shader));
        }
        Ok(())
    }
    pub fn trim(&mut self, dl: &DisplayList) {
        let used: std::collections::HashSet<_> =
            dl.fragments.iter().map(|f| f.id.to_ffi()).collect();
        self.cache.retain(|id, _| used.contains(id));
    }

    pub fn shader(&self, id: u64) -> &ID3D11PixelShader {
        &self.cache[&id].1
    }
}

fn compile(device: &ID3D11Device, source: &str) -> Result<ID3D11PixelShader> {
    // SM5 links the pixel inputs to the vertex outputs by packed register.
    // Preserve the four unused locations in the quad vertex signature.
    let tail = fragment::EPILOGUE
        .replace(
            "@location(6) clip:",
            "
    @location(3) kui_border: vec4<f32>,
    @location(4) kui_params: vec4<f32>,
    @location(5) kui_uv: vec2<f32>,
    @location(6) clip:",
        )
        .replace(
            "@location(10) pre:",
            "
    @location(9) kui_seg: vec4<f32>,
    @location(10) pre:",
        );
    let wgsl = format!("{}\n{source}\n{tail}", fragment::PRELUDE);
    let hlsl = hlsl::translate(&wgsl).map_err(|e| Error::new(E_FAIL, e))?;
    let (_, name) = hlsl
        .entries
        .iter()
        .find(|(name, _)| name == fragment::ENTRY_POINT)
        .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
    pixel_shader(device, &bytecode(&hlsl.text, name, false)?)
}

pub(super) fn bytecode(text: &str, name: &str, vertex: bool) -> Result<Vec<u8>> {
    let entry = CString::new(name).map_err(|_| Error::from_hresult(E_INVALIDARG))?;
    let (mut code, mut errors) = (None, None);
    // SAFETY: shader source and entry point remain live until D3DCompile
    // returns. No include handler or filesystem access is supplied.
    unsafe {
        let status = D3DCompile(
            text.as_ptr().cast(),
            text.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            if vertex { s!("vs_5_0") } else { s!("ps_5_0") },
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Err(e) = status {
            if let Some(msg) = errors {
                return Err(Error::new(e.code(), String::from_utf8_lossy(bytes(&msg))));
            }
            return Err(e);
        }
        Ok(bytes(&created(code)?).to_vec())
    }
}

unsafe fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: the returned slice borrows this compiler-owned blob.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
