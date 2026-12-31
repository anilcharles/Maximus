//! Pictures on the surfaces of other objects, such as cracks, dirt and signs. See decal.wgsl.

use wgpu::{TextureFormat as Format, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    materials::Graphs,
    profiler::Profiler,
    scene_data::SceneData,
};

pub struct Decals {
    pipeline: wgpu::RenderPipeline,
    /// A copy of the directions of the surfaces that decals are put on.
    below: TextureView,
    bindings: wgpu::BindGroup,
}

pub struct Inputs<'a> {
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub color: &'a TextureView,
    pub normal: &'a TextureView,
    pub depth: &'a TextureView,
}

pub fn create_pipeline(
    device: &wgpu::Device,
    graphs: &Graphs,
    formats: [Format; 2],
) -> wgpu::RenderPipeline {
    // With virtual texturing, it still reads whole images, which are small then.
    let source = include_str!("shaders/decal.wgsl");
    let module = gfx::shader_with(device, "decals", &graphs.shader_code(), source);
    let part = |src_factor, dst_factor| wgpu::BlendComponent {
        src_factor,
        dst_factor,
        operation: wgpu::BlendOperation::Add,
    };
    let mixed = wgpu::BlendState {
        color: part(
            wgpu::BlendFactor::SrcAlpha,
            wgpu::BlendFactor::OneMinusSrcAlpha,
        ),
        alpha: part(wgpu::BlendFactor::Zero, wgpu::BlendFactor::OneMinusSrcAlpha),
    };
    let [color, normal] = formats;
    let targets = [
        Some(wgpu::ColorTargetState {
            format: color,
            blend: Some(mixed),
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: normal,
            blend: None,
            write_mask: wgpu::ColorWrites::COLOR,
        }),
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("decals"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            // The sides that face away are seen even from inside.
            cull_mode: Some(wgpu::Face::Front),
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Decals {
    pub fn new(device: &wgpu::Device, pipeline: wgpu::RenderPipeline, inputs: &Inputs) -> Self {
        let texture = inputs.normal.texture();
        let size = (texture.width(), texture.height());
        let below = gfx::texture(
            device,
            "below decals",
            size,
            texture.format(),
            Usage::COPY_DST,
        );
        let data = inputs.data;
        let bindings = gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, data.decals.as_entire_binding()),
                (2, data.materials.as_entire_binding()),
                (3, view(inputs.depth)),
                (4, view(&below)),
                (5, view(&data.colors)),
                (6, view(&data.values)),
                (7, wgpu::BindingResource::Sampler(&data.image_sampler)),
                (8, data.parameters.as_entire_binding()),
            ],
        );
        Self {
            pipeline,
            below,
            bindings,
        }
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let normal = inputs.normal.texture();
        encoder.copy_texture_to_texture(
            normal.as_image_copy(),
            self.below.texture().as_image_copy(),
            normal.size(),
        );
        let attachments = [inputs.color, inputs.normal].map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("decals"),
            color_attachments: &attachments,
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render("decals")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.draw(0..36, 0..inputs.data.decal_count);
    }
}
