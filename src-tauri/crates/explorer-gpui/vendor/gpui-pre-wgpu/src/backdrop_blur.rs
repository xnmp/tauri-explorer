//! explorer-gpui patch (PS-15): the pass for `BackdropBlur` primitives.
//!
//! A blur samples what is drawn so far, which a render pass cannot read, so
//! the frame's main pass ends where a blur batch begins. For each blur, the
//! region it reads is copied from the target, blurred along x into a scratch
//! texture, and blurred along y back into the target, inside the blur's
//! rounded shape. The caller then resumes the main pass, loading the target.

use anyhow::{Context as _, Result};
use bytemuck::{Pod, Zeroable};
use gpui::{BackdropBlur, Bounds, DevicePixels, ScaledPixels, Size};

/// The widest kernel, in pixels each side of the centre; wider blurs are clamped.
const MAX_RADIUS: i32 = 128;
/// Below this standard deviation a blur changes nothing visible.
const MIN_SIGMA: f32 = 0.05;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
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
    source: wgpu::Texture,
    source_view: wgpu::TextureView,
    /// The horizontally blurred copy.
    _scratch: wgpu::Texture,
    scratch_view: wgpu::TextureView,
}

pub(crate) struct BackdropBlurPass {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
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
    fn covering_pixels(self) -> ([u32; 2], [u32; 2]) {
        let min = [self.0[0].floor() as u32, self.0[1].floor() as u32];
        let max = [self.0[2].ceil() as u32, self.0[3].ceil() as u32];
        (min, [max[0] - min[0], max[1] - min[1]])
    }
}

impl BackdropBlurPass {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("backdrop_blur_layout"),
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
                texture_entry(1),
                texture_entry(2),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("backdrop_blur_shaders"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders_backdrop_blur.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("backdrop_blur_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |label, fragment_entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment_entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            format,
            horizontal: pipeline("backdrop_blur_horizontal", "fs_horizontal"),
            vertical: pipeline("backdrop_blur_vertical", "fs_vertical"),
            layout,
            textures: None,
        }
    }

    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn ensure_textures(&mut self, device: &wgpu::Device, size: Size<DevicePixels>) {
        if self.textures.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let create = |label, usage| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.width.0 as u32,
                    height: size.height.0 as u32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            (texture, view)
        };
        let (source, source_view) = create("backdrop_blur_source", wgpu::TextureUsages::COPY_DST);
        let (scratch, scratch_view) = create(
            "backdrop_blur_scratch",
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        self.textures = Some(Textures {
            size,
            source,
            source_view,
            _scratch: scratch,
            scratch_view,
        });
    }

    /// Blurs the target under each of `blurs`, in order. `target` must have
    /// `COPY_SRC` usage and the format this pass was built for.
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        target_view: &wgpu::TextureView,
        size: Size<DevicePixels>,
        blurs: &[BackdropBlur],
    ) -> Result<()> {
        self.ensure_textures(device, size);
        let textures = self.textures.as_ref().expect("textures were just ensured");
        let viewport = Rect([0.0, 0.0, size.width.0 as f32, size.height.0 as f32]);
        for blur in blurs {
            let sigma = blur.sigma.0;
            let shape = Rect::from_bounds(blur.bounds);
            let drawn = shape
                .intersect(Rect::from_bounds(blur.content_mask.bounds))
                .intersect(viewport);
            if sigma.is_nan() || sigma < MIN_SIGMA || drawn.is_empty() {
                continue;
            }
            let radius = ((sigma * 3.0).ceil() as i32).min(MAX_RADIUS);
            let reach = radius as f32;
            // The kernel reads `reach` pixels beyond what is drawn, along x
            // for the first pass and along y for the second.
            let (origin, extent) = drawn
                .dilate(reach, reach)
                .intersect(viewport)
                .covering_pixels();
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: target,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: origin[0],
                        y: origin[1],
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &textures.source,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: origin[0],
                        y: origin[1],
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: extent[0],
                    height: extent[1],
                    depth_or_array_layers: 1,
                },
            );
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
                device,
                encoder,
                &self.horizontal,
                &params(rows),
                &textures.source_view,
                &textures.source_view,
                &textures.scratch_view,
            )?;
            self.run_pass(
                device,
                encoder,
                &self.vertical,
                &params(drawn),
                &textures.scratch_view,
                &textures.source_view,
                target_view,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_pass(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        params: &Params,
        input: &wgpu::TextureView,
        source: &wgpu::TextureView,
        output: &wgpu::TextureView,
    ) -> Result<()> {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("backdrop_blur_params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        buffer
            .slice(..)
            .get_mapped_range_mut()
            .context("mapping the blur parameters")?
            .copy_from_slice(bytemuck::bytes_of(params));
        buffer.unmap();
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("backdrop_blur_bind_group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(input),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(source),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("backdrop_blur_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..4, 0..1);
        Ok(())
    }
}
