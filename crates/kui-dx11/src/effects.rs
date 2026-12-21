//! The blur kernels and group placement come from kui-core. Scratch is
//! shared by serial submissions and released on a frame without the effect.
use super::*;
use kui_core::gpu::{backdrop, groups};

pub(super) struct Target {
    pub texture: ID3D11Texture2D,
    pub view: ID3D11ShaderResourceView,
    pub rt: ID3D11RenderTargetView,
    pub size: (u32, u32),
}

impl Target {
    fn new(dev: &ID3D11Device, size: (u32, u32)) -> Result<Self> {
        let mut desc = texture_desc(size.0, size.1, FORMAT, D3D11_BIND_RENDER_TARGET);
        desc.BindFlags |= D3D11_BIND_SHADER_RESOURCE.0 as u32;
        let (mut texture, mut view) = (None, None);
        unsafe {
            dev.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = created(texture)?;
            dev.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            Ok(Self {
                rt: target(dev, &texture)?,
                texture,
                view: created(view)?,
                size,
            })
        }
    }
}

#[derive(Default)]
pub(super) struct Groups {
    pub plans: Vec<groups::Plan>,
    pub targets: [Option<Target>; 2],
    pub kids: groups::Order,
    stack: Vec<u32>,
}

impl Groups {
    pub fn prepare(&mut self, dev: &ID3D11Device, dl: &DisplayList, active: bool) -> Result<()> {
        self.plans.clear();
        if !active {
            self.targets = [None, None];
            return Ok(());
        }
        groups::plan(&dl.quads, &mut self.plans, &mut self.stack);
        let sizes = groups::pack(&mut self.plans, dl.viewport.w.ceil() as u32, 16384)
            .ok_or_else(|| Error::new(E_FAIL, "D3D11 opacity group texture limit exceeded"))?;
        let n = self.plans.len();
        self.kids
            .build(&self.plans, n + 1, |p| (p.parent as usize).min(n));
        for (slot, (w, h)) in self.targets.iter_mut().zip(sizes) {
            if w == 0 || h == 0 {
                *slot = None;
                continue;
            }
            let (old_w, old_h) = slot.as_ref().map_or((0, 0), |t| t.size);
            if old_w < w || old_h < h {
                let size = (
                    old_w.max(w).next_multiple_of(256),
                    old_h.max(h).next_multiple_of(256),
                );
                *slot = Some(Target::new(dev, size)?);
            }
        }
        Ok(())
    }
}

pub(super) struct Blur {
    vs: ID3D11VertexShader,
    down: ID3D11PixelShader,
    horizontal: ID3D11PixelShader,
    vertical: ID3D11PixelShader,
    composite: ID3D11PixelShader,
    params: ID3D11Buffer,
    sharp: Target,
    ping: Target,
    pong: Target,
}

impl Blur {
    pub fn fit(
        slot: &mut Option<Self>,
        device: &ID3D11Device,
        plans: &[backdrop::Blur],
        size: (u32, u32),
    ) -> Result<()> {
        if plans.is_empty() {
            *slot = None;
            return Ok(());
        }
        let need = backdrop::need(plans);
        let sharp = backdrop::grow(
            slot.as_ref().map_or((0, 0), |b| b.sharp.size),
            need.sharp,
            size,
        );
        let down = backdrop::grow(
            slot.as_ref().map_or((0, 0), |b| b.ping.size),
            need.down,
            size,
        );
        if let Some(b) = slot {
            if let Some(s) = sharp {
                b.sharp = Target::new(device, s)?;
            }
            if let Some(s) = down {
                b.ping = Target::new(device, s)?;
                b.pong = Target::new(device, s)?;
            }
        } else {
            *slot = Some(Self {
                vs: vertex_shader(device, shader!("blur", "vs"))?,
                down: pixel_shader(device, shader!("blur", "fs_down"))?,
                horizontal: pixel_shader(device, shader!("blur", "fs_blur_h"))?,
                vertical: pixel_shader(device, shader!("blur", "fs_blur_v"))?,
                composite: pixel_shader(device, shader!("blur", "fs_composite"))?,
                params: buffer(
                    device,
                    size_of::<backdrop::Params>(),
                    D3D11_BIND_CONSTANT_BUFFER,
                )?,
                sharp: Target::new(device, sharp.unwrap())?,
                ping: Target::new(device, down.unwrap())?,
                pong: Target::new(device, down.unwrap())?,
            });
        }
        Ok(())
    }

    pub fn draw(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &ID3D11RenderTargetView,
        plan: &backdrop::Blur,
        size: [f32; 2],
    ) -> Result<()> {
        let [x, y, w, h] = plan.region;
        let region = D3D11_BOX {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
            front: 0,
            back: 1,
        };
        let mut params = plan.params;
        params.sizes[2] = self.ping.size.0 as f32;
        params.sizes[3] = self.ping.size.1 as f32;
        params.sharp_size = [self.sharp.size.0 as f32, self.sharp.size.1 as f32, 0., 0.];
        upload(ctx, &self.params, &params)?;
        // SAFETY: each pass samples only unbound targets. The plan clips
        // the source box and the final scissor to the current frame.
        unsafe {
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(1, Some(&[None, None]));
            ctx.CopySubresourceRegion(
                &self.sharp.texture,
                0,
                0,
                0,
                0,
                &frame.GetResource()?,
                0,
                Some(&region),
            );
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            let [dw, dh] = plan.down;
            viewport(ctx, [dw as f32, dh as f32], [0.; 2], [0, 0, dw, dh]);
            for (source, dest, ps) in [
                (&self.sharp, &self.ping, &self.down),
                (&self.ping, &self.pong, &self.horizontal),
                (&self.pong, &self.ping, &self.vertical),
            ] {
                ctx.OMSetRenderTargets(Some(&[Some(dest.rt.clone())]), None);
                ctx.PSSetShaderResources(1, Some(&[Some(source.view.clone())]));
                ctx.PSSetShader(ps, None);
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(1, Some(&[None]));
            }
            ctx.OMSetRenderTargets(Some(&[Some(frame.clone())]), None);
            ctx.PSSetShaderResources(
                1,
                Some(&[Some(self.ping.view.clone()), Some(self.sharp.view.clone())]),
            );
            ctx.PSSetShader(&self.composite, None);
            viewport(ctx, size, [0.; 2], plan.scissor);
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(1, Some(&[None, None]));
        }
        Ok(())
    }
}

pub(super) struct Ground {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    texture: Texture,
    uv: ID3D11Buffer,
}
impl Ground {
    pub fn new(dev: &ID3D11Device, rgba: &[u8], dimensions: [u32; 2]) -> Result<Self> {
        Ok(Self {
            vs: vertex_shader(dev, shader!("ground", "vs"))?,
            ps: pixel_shader(dev, shader!("ground", "fs"))?,
            texture: Texture::new(dev, dimensions, rgba, 0)?,
            uv: buffer(dev, 16, D3D11_BIND_CONSTANT_BUFFER)?,
        })
    }
    pub fn draw(&self, ctx: &ID3D11DeviceContext, uv: [f32; 4]) -> Result<()> {
        upload(ctx, &self.uv, &uv)?;
        unsafe {
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.uv.clone())]));
            ctx.PSSetShaderResources(1, Some(&[Some(self.texture.view.clone())]));
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.Draw(4, 0);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.PSSetShaderResources(1, Some(&[None]));
        }
        Ok(())
    }
}
