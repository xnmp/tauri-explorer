//! explorer-gpui patch (PS-15): the pass for `BackdropBlur` primitives.
//!
//! A blur samples what is drawn so far, which a render pass cannot read, so
//! the frame's main pass ends where a blur batch begins. For each blur, the
//! region it reads is copied from the target, blurred along x into a scratch
//! texture, and blurred along y back into the target, inside the blur's
//! rounded shape. The caller then resumes the main pass, loading the target.
//!
//! Not verified on a Mac from the host this was written on: see the README's
//! third-party-code section for what CI must check.

use crate::metal_renderer::{build_pipeline_state, new_command_encoder_for_texture};
use anyhow::{Context as _, Result};
use gpui::{BackdropBlur, Bounds, DevicePixels, ScaledPixels, Size};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_metal::{
    MTLBlitCommandEncoder, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLDevice,
    MTLLibrary, MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRenderCommandEncoder,
    MTLRenderPipelineState, MTLSize, MTLStorageMode, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage,
};
use std::{mem, ptr};

/// The widest kernel, in pixels each side of the centre; wider blurs are clamped.
const MAX_RADIUS: i32 = 128;
/// Below this standard deviation a blur changes nothing visible.
const MIN_SIGMA: f32 = 0.05;

/// `BackdropBlurParams` in `shaders.metal`.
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

struct Textures {
    size: Size<DevicePixels>,
    /// The copy of the target the blur reads.
    source: Retained<ProtocolObject<dyn MTLTexture>>,
    /// The horizontally blurred copy.
    scratch: Retained<ProtocolObject<dyn MTLTexture>>,
}

pub(crate) struct BackdropBlurPass {
    horizontal: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    vertical: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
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

    /// The whole pixels that contain this rectangle, as an origin and a size.
    fn covering_pixels(self) -> ([usize; 2], [usize; 2]) {
        let min = [self.0[0].floor() as usize, self.0[1].floor() as usize];
        let max = [self.0[2].ceil() as usize, self.0[3].ceil() as usize];
        (min, [max[0] - min[0], max[1] - min[1]])
    }
}

impl BackdropBlurPass {
    pub(crate) fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        library: &ProtocolObject<dyn MTLLibrary>,
    ) -> Result<Self> {
        // Blending is off: the vertical pass mixes with the copy itself.
        let pipeline = |label, fragment| {
            build_pipeline_state(
                device,
                library,
                label,
                "backdrop_blur_vertex",
                fragment,
                MTLPixelFormat::BGRA8Unorm,
                false,
            )
        };
        Ok(Self {
            horizontal: pipeline(
                "backdrop_blur_horizontal",
                "backdrop_blur_horizontal_fragment",
            )?,
            vertical: pipeline("backdrop_blur_vertical", "backdrop_blur_vertical_fragment")?,
            textures: None,
        })
    }

    fn ensure_textures(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        size: Size<DevicePixels>,
    ) -> Result<()> {
        if self.textures.as_ref().is_some_and(|t| t.size == size) {
            return Ok(());
        }
        let create = |usage| {
            let descriptor = MTLTextureDescriptor::new();
            // SAFETY: The size is the size of an existing render target, which the device supports.
            unsafe {
                descriptor.setWidth(size.width.0 as usize);
                descriptor.setHeight(size.height.0 as usize);
            }
            descriptor.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
            descriptor.setUsage(usage);
            descriptor.setStorageMode(MTLStorageMode::Private);
            device
                .newTextureWithDescriptor(&descriptor)
                .context("allocating backdrop blur texture")
        };
        self.textures = Some(Textures {
            size,
            source: create(MTLTextureUsage::ShaderRead)?,
            scratch: create(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead)?,
        });
        Ok(())
    }

    /// Blurs the target under each of `blurs`, in order. The caller has ended
    /// its encoder on the command buffer; `depth_texture` is the size of
    /// `target`, which the passes' pipelines need attached and do not use.
    pub(crate) fn encode(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        depth_texture: &ProtocolObject<dyn MTLTexture>,
        size: Size<DevicePixels>,
        blurs: &[BackdropBlur],
    ) -> Result<()> {
        self.ensure_textures(device, size)?;
        let textures = self.textures.as_ref().context("backdrop blur textures")?;
        let viewport = Rect([0.0, 0.0, size.width.0 as f32, size.height.0 as f32]);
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
            let (origin, extent) = drawn
                .dilate(reach, reach)
                .intersect(viewport)
                .covering_pixels();
            let blit = command_buffer
                .blitCommandEncoder()
                .context("creating blit command encoder")?;
            let at = MTLOrigin {
                x: origin[0],
                y: origin[1],
                z: 0,
            };
            // SAFETY: Both textures are the size of the target and the region is inside it.
            unsafe {
                blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    target,
                    0,
                    0,
                    at,
                    MTLSize {
                        width: extent[0],
                        height: extent[1],
                        depth: 1,
                    },
                    &textures.source,
                    0,
                    0,
                    at,
                );
            }
            blit.endEncoding();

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
            run_pass(
                command_buffer,
                &textures.scratch,
                depth_texture,
                size,
                // Cleared: only the rows the second pass reads are drawn.
                Some(MTLClearColor {
                    red: 0.,
                    green: 0.,
                    blue: 0.,
                    alpha: 0.,
                }),
                &self.horizontal,
                &params(rows),
                &[&textures.source],
            )?;
            run_pass(
                command_buffer,
                target,
                depth_texture,
                size,
                None,
                &self.vertical,
                &params(drawn),
                &[&textures.scratch, &textures.source],
            )?;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn run_pass(
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    output: &ProtocolObject<dyn MTLTexture>,
    depth_texture: &ProtocolObject<dyn MTLTexture>,
    size: Size<DevicePixels>,
    clear_color: Option<MTLClearColor>,
    pipeline: &ProtocolObject<dyn MTLRenderPipelineState>,
    params: &Params,
    textures: &[&Retained<ProtocolObject<dyn MTLTexture>>],
) -> Result<()> {
    let encoder =
        new_command_encoder_for_texture(command_buffer, output, depth_texture, size, clear_color)?;
    encoder.setRenderPipelineState(pipeline);
    // SAFETY: `Params` matches `BackdropBlurParams` in the shaders, which read
    // it from buffer 0 in both stages; Metal copies the bytes.
    unsafe {
        let bytes = ptr::NonNull::from(params).cast();
        encoder.setVertexBytes_length_atIndex(bytes, mem::size_of::<Params>(), 0);
        encoder.setFragmentBytes_length_atIndex(bytes, mem::size_of::<Params>(), 0);
    }
    // SAFETY: Texture slots 0 and 1 are the fragment functions' only textures.
    unsafe {
        for (index, texture) in textures.iter().enumerate() {
            encoder.setFragmentTexture_atIndex(Some(texture), index);
        }
        encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
            MTLPrimitiveType::TriangleStrip,
            0,
            4,
            1,
            0,
        );
    }
    encoder.endEncoding();
    Ok(())
}
