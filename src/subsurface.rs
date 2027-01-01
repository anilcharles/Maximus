//! Light that gets into skin, wax or marble and comes out next to where it went in. See
//! subsurface.wgsl.

use glam::UVec2;
use wgpu::{TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::HDR_FORMAT,
};

/// How far light can get, in millimeters. Must match `FURTHEST_LIGHT` in common.wgsl.
pub const FURTHEST: f32 = 20.0;

pub fn create_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let module = gfx::shader(
        device,
        "subsurface",
        include_str!("shaders/subsurface.wgsl"),
    );
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("subsurface"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: HDR_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// What the lighting puts the matte light of such surfaces in. A single pixel if it is off.
pub fn matte_light(device: &wgpu::Device, size: UVec2, on: bool) -> TextureView {
    let size = if on { size } else { UVec2::ONE };
    gfx::texture(
        device,
        "matte light",
        size.into(),
        HDR_FORMAT,
        Usage::STORAGE_BINDING,
    )
}

pub struct Subsurface {
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
}

impl Subsurface {
    pub fn new(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        frame_buffer: &wgpu::Buffer,
        [color, depth, matte, traits]: [&TextureView; 4],
    ) -> Self {
        let layout = pipeline.get_bind_group_layout(0);
        let resources = [
            (0, frame_buffer.as_entire_binding()),
            (1, view(color)),
            (2, view(depth)),
            (3, view(matte)),
            (4, view(traits)),
        ];
        Self {
            pipeline: pipeline.clone(),
            bindings: gfx::bind(device, &layout, &resources),
        }
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        lit: &TextureView,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("subsurface"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: lit,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: (profiler.as_mut()).map(|profiler| profiler.render("subsurface")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}
