//! Water with waves, drawn on the lit picture. See water.wgsl.

use wgpu::TextureView;

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::{DEPTH_FORMAT, HDR_FORMAT, MOTION_FORMAT},
    scene_data::SceneData,
};

/// Each water has this many squares along its sides, which move up and down. Must match `SIDE` in
/// water.wgsl.
const SIDE: u32 = 160;

pub struct Water {
    pipeline: wgpu::RenderPipeline,
    /// Copies of the picture and its depths without water.
    below: TextureView,
    depth_below: TextureView,
    bindings: wgpu::BindGroup,
}

pub struct Inputs<'a> {
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub views: wgpu::BindingResource<'a>,
    pub shadow_map: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub linear_sampler: &'a wgpu::Sampler,
    pub environment: &'a TextureView,
    pub environment_sampler: &'a wgpu::Sampler,
    pub cloud_noise: &'a crate::air::CloudNoise,
    pub lit: &'a TextureView,
    pub depth: &'a TextureView,
    pub motion: &'a TextureView,
}

pub fn create_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let module = gfx::shader(device, "water", include_str!("shaders/water.wgsl"));
    gfx::render_pipeline(
        device,
        "water",
        &module,
        // It is seen from below too.
        Default::default(),
        Some(gfx::closest_wins(DEPTH_FORMAT)),
        &[Some(HDR_FORMAT.into()), Some(MOTION_FORMAT.into())],
    )
}

impl Water {
    pub fn new(device: &wgpu::Device, pipeline: wgpu::RenderPipeline, inputs: &Inputs) -> Self {
        let below = gfx::copy_of(device, "below water", inputs.lit);
        let depth_below = gfx::copy_of(device, "depth below water", inputs.depth);
        let sampler = wgpu::BindingResource::Sampler;
        let bindings = gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, inputs.data.waters.as_entire_binding()),
                (2, inputs.data.materials.as_entire_binding()),
                (3, view(&below)),
                (4, view(&depth_below)),
                (5, sampler(inputs.linear_sampler)),
                (6, inputs.views.clone()),
                (7, view(inputs.shadow_map)),
                (8, sampler(inputs.shadow_sampler)),
                (20, view(inputs.environment)),
                (21, sampler(inputs.environment_sampler)),
                (24, view(&inputs.cloud_noise.texture)),
                (25, sampler(&inputs.cloud_noise.sampler)),
            ],
        );
        Self {
            pipeline,
            below,
            depth_below,
            bindings,
        }
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        profiler: &mut Option<&mut Profiler>,
    ) {
        gfx::copy(encoder, inputs.lit, &self.below);
        gfx::copy(encoder, inputs.depth, &self.depth_below);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water"),
            color_attachments: &[inputs.lit, inputs.motion].map(gfx::draw_on),
            depth_stencil_attachment: gfx::draw_on_depth(inputs.depth),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render("water")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.draw(0..SIDE * SIDE * 6, 0..inputs.data.water_count);
    }
}
