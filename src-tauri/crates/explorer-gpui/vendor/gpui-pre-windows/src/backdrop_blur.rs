//! explorer-gpui patch (PS-15): the pass for `BackdropBlur` primitives.
//!
//! A blur samples what is drawn so far. For each blur, the region it reads is
//! copied from the target, blurred along x into a scratch texture, and blurred
//! along y back into the target, inside the blur's rounded shape. Direct3D 11
//! has no render passes to end: the caller rebinds the target after.
//!
//! Not verified on Windows from the host this was written on: see the
//! README's third-party-code section for what CI must check.

use crate::directx_renderer::{
    RENDER_TARGET_FORMAT, create_constant_buffer, create_fragment_shader,
    create_opaque_blend_state, create_vertex_shader,
    shader_resources::{RawShaderBytes, ShaderModule, ShaderTarget},
    update_buffer,
};
use anyhow::{Context, Result};
use gpui::{BackdropBlur, Bounds, ScaledPixels};
use std::slice;
use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, Direct3D11::*, Dxgi::Common::DXGI_SAMPLE_DESC,
};

/// The widest kernel, in pixels each side of the centre; wider blurs are clamped.
const MAX_RADIUS: i32 = 128;
/// Below this standard deviation a blur changes nothing visible.
const MIN_SIGMA: f32 = 0.05;
/// `b2`, `t4` and `t5` in `shaders.hlsl`: past every register the other shaders declare (`path_paints` is `t3`).
const PARAMS_SLOT: u32 = 2;
const INPUT_SLOT: u32 = 4;

/// `BackdropBlurParams` in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    viewport_size: [f32; 2],
    sigma: f32,
    radius: i32,
    rect: [f32; 4],
    bounds: [f32; 4],
    corner_radii: [f32; 4],
}

struct Stage {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
}

impl Stage {
    fn new(device: &ID3D11Device, module: ShaderModule) -> Result<Self> {
        let vertex = RawShaderBytes::new(module, ShaderTarget::Vertex)?;
        let fragment = RawShaderBytes::new(module, ShaderTarget::Fragment)?;
        Ok(Self {
            vertex: create_vertex_shader(device, vertex.as_bytes())?,
            fragment: create_fragment_shader(device, fragment.as_bytes())?,
        })
    }
}

struct Textures {
    size: (u32, u32),
    /// The copy of the target the blur reads.
    source: ID3D11Texture2D,
    source_view: Option<ID3D11ShaderResourceView>,
    /// The horizontally blurred copy.
    scratch_view: Option<ID3D11ShaderResourceView>,
    scratch_target: Option<ID3D11RenderTargetView>,
}

pub(crate) struct BackdropBlurPass {
    horizontal: Stage,
    vertical: Stage,
    params: Option<ID3D11Buffer>,
    blend_state: ID3D11BlendState,
    textures: Option<Textures>,
}

/// A pixel rectangle: min x, min y, max x, max y.
#[derive(Clone, Copy)]
struct Rect([f32; 4]);

impl Rect {
    fn from_bounds(bounds: Bounds<ScaledPixels>) -> Self {
        Self([
            bounds.origin.x.0,
            bounds.origin.y.0,
            bounds.origin.x.0 + bounds.size.width.0,
            bounds.origin.y.0 + bounds.size.height.0,
        ])
    }

    fn intersect(self, other: Self) -> Self {
        Self([
            self.0[0].max(other.0[0]),
            self.0[1].max(other.0[1]),
            self.0[2].min(other.0[2]),
            self.0[3].min(other.0[3]),
        ])
    }

    fn dilate(self, x: f32, y: f32) -> Self {
        Self([self.0[0] - x, self.0[1] - y, self.0[2] + x, self.0[3] + y])
    }

    fn is_empty(self) -> bool {
        self.0[2] <= self.0[0] || self.0[3] <= self.0[1]
    }

    /// The whole pixels that contain this rectangle: left, top, right, bottom.
    fn covering_pixels(self) -> [u32; 4] {
        [
            self.0[0].floor() as u32,
            self.0[1].floor() as u32,
            self.0[2].ceil() as u32,
            self.0[3].ceil() as u32,
        ]
    }
}

impl BackdropBlurPass {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            horizontal: Stage::new(device, ShaderModule::BackdropBlurHorizontal)?,
            vertical: Stage::new(device, ShaderModule::BackdropBlurVertical)?,
            params: create_constant_buffer::<Params>(device)?,
            // Blending is off: the vertical pass mixes with the copy itself.
            blend_state: create_opaque_blend_state(device)?,
            textures: None,
        })
    }

    fn ensure_textures(&mut self, device: &ID3D11Device, size: (u32, u32)) -> Result<()> {
        if self.textures.as_ref().is_some_and(|t| t.size == size) {
            return Ok(());
        }
        let create = |bind_flags: D3D11_BIND_FLAG| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: RENDER_TARGET_FORMAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind_flags.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut texture = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
            texture.context("creating backdrop blur texture")
        };
        let source = create(D3D11_BIND_SHADER_RESOURCE)?;
        let scratch = create(D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET)?;
        let (mut source_view, mut scratch_view, mut scratch_target) = (None, None, None);
        unsafe {
            device.CreateShaderResourceView(&source, None, Some(&mut source_view))?;
            device.CreateShaderResourceView(&scratch, None, Some(&mut scratch_view))?;
            device.CreateRenderTargetView(&scratch, None, Some(&mut scratch_target))?;
        }
        self.textures = Some(Textures {
            size,
            source,
            source_view,
            scratch_view,
            scratch_target,
        });
        Ok(())
    }

    /// Blurs `target` under each of `blurs`, in order. Leaves the output
    /// merger, viewport, shaders and constant buffers `b2` as it set them; the
    /// caller binds its own again.
    pub(crate) fn encode(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        target_view: &Option<ID3D11RenderTargetView>,
        blurs: &[BackdropBlur],
    ) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { target.GetDesc(&mut desc) };
        let size = (desc.Width, desc.Height);
        self.ensure_textures(device, size)?;
        let textures = self.textures.as_ref().context("backdrop blur textures")?;
        let viewport = Rect([0.0, 0.0, size.0 as f32, size.1 as f32]);
        for blur in blurs {
            let sigma = blur.sigma.0;
            let drawn = Rect::from_bounds(blur.bounds)
                .intersect(Rect::from_bounds(blur.content_mask.bounds))
                .intersect(viewport);
            if sigma.is_nan() || sigma < MIN_SIGMA || drawn.is_empty() {
                continue;
            }
            let radius = ((sigma * 3.0).ceil() as i32).min(MAX_RADIUS);
            let reach = radius as f32;
            // The kernel reads `reach` pixels beyond what is drawn.
            let [left, top, right, bottom] = drawn
                .dilate(reach, reach)
                .intersect(viewport)
                .covering_pixels();
            let region = D3D11_BOX {
                left,
                top,
                front: 0,
                right,
                bottom,
                back: 1,
            };
            unsafe {
                context.CopySubresourceRegion(
                    &textures.source,
                    0,
                    left,
                    top,
                    0,
                    target,
                    0,
                    Some(std::ptr::from_ref(&region)),
                );
            }
            let params = |rect: Rect| Params {
                viewport_size: [viewport.0[2], viewport.0[3]],
                sigma,
                radius,
                rect: rect.0,
                bounds: [
                    blur.bounds.origin.x.0,
                    blur.bounds.origin.y.0,
                    blur.bounds.size.width.0,
                    blur.bounds.size.height.0,
                ],
                corner_radii: [
                    blur.corner_radii.top_left.0,
                    blur.corner_radii.top_right.0,
                    blur.corner_radii.bottom_right.0,
                    blur.corner_radii.bottom_left.0,
                ],
            };
            // The second pass reads `reach` rows each side of what it draws.
            let rows = drawn.dilate(0.0, reach).intersect(viewport);
            self.run_pass(
                context,
                &self.horizontal,
                &params(rows),
                &textures.scratch_target,
                [&textures.source_view, &textures.source_view],
                size,
            )?;
            self.run_pass(
                context,
                &self.vertical,
                &params(drawn),
                target_view,
                [&textures.scratch_view, &textures.source_view],
                size,
            )?;
        }
        Ok(())
    }

    fn run_pass(
        &self,
        context: &ID3D11DeviceContext,
        stage: &Stage,
        params: &Params,
        output: &Option<ID3D11RenderTargetView>,
        inputs: [&Option<ID3D11ShaderResourceView>; 2],
        size: (u32, u32),
    ) -> Result<()> {
        let params_buffer = self.params.as_ref().context("backdrop blur parameters")?;
        update_buffer(context, params_buffer, slice::from_ref(params))?;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: size.0 as f32,
            Height: size.1 as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            context.OMSetRenderTargets(Some(slice::from_ref(output)), None);
            context.RSSetViewports(Some(slice::from_ref(&viewport)));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(&stage.vertex, None);
            context.PSSetShader(&stage.fragment, None);
            context.OMSetBlendState(&self.blend_state, None, 0xFFFFFFFF);
            context.VSSetConstantBuffers(PARAMS_SLOT, Some(slice::from_ref(&self.params)));
            context.PSSetConstantBuffers(PARAMS_SLOT, Some(slice::from_ref(&self.params)));
            context.PSSetShaderResources(INPUT_SLOT, Some(&[inputs[0].clone(), inputs[1].clone()]));
            context.Draw(4, 0);
            // A texture bound for reading cannot also be the next pass's target.
            context.PSSetShaderResources(INPUT_SLOT, Some(&[None, None]));
        }
        Ok(())
    }
}
