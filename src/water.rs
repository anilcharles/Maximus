//! Water with waves, drawn on the lit picture. See water.wgsl.

use wgpu::{BufferUsages, TextureView};

use crate::{
    currents::{Header, Shown},
    gfx::{self, view},
    profiler::Profiler,
    renderer::{DEPTH_FORMAT, HDR_FORMAT, MOTION_FORMAT},
    scene_data::SceneData,
};

/// Each water has this many squares along its sides, which move up and down. Must match `SIDE` in
/// water.wgsl.
const SIDE: u32 = 160;

/// The instances that draw the grids of waters that move come after this. Must match `GRIDS` in water.wgsl.
const GRIDS: u32 = 1 << 16;

pub struct Water {
    pipeline: wgpu::RenderPipeline,
    /// Copies of the picture and its depths without water.
    below: TextureView,
    depth_below: TextureView,
    /// How each water moves, and its columns. See currents.rs.
    headers: wgpu::Buffer,
    columns: wgpu::Buffer,
    /// Which columns those are.
    number: u64,
    bindings: wgpu::BindGroup,
}

pub struct Inputs<'a> {
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub views: wgpu::BindingResource<'a>,
    pub shadow_map: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub shown: &'a Shown,
    pub places: &'a [usize],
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
        let usage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let headers = gfx::buffer(
            device,
            "moving waters",
            &vec![Header::default(); inputs.places.len().max(1)],
            usage,
        );
        let count = inputs.shown.columns.len().max(1);
        let columns = gfx::buffer(device, "columns of water", &vec![[0_u32; 3]; count], usage);
        let bindings = Self::bind(
            device,
            &pipeline,
            [&below, &depth_below],
            [&headers, &columns],
            inputs,
        );
        Self {
            pipeline,
            below,
            depth_below,
            headers,
            columns,
            number: 0,
            bindings,
        }
    }

    fn bind(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        [below, depth_below]: [&TextureView; 2],
        [headers, columns]: [&wgpu::Buffer; 2],
        inputs: &Inputs,
    ) -> wgpu::BindGroup {
        let sampler = wgpu::BindingResource::Sampler;
        gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, inputs.data.waters.as_entire_binding()),
                (2, inputs.data.materials.as_entire_binding()),
                (3, view(below)),
                (4, view(depth_below)),
                (5, sampler(inputs.linear_sampler)),
                (6, inputs.views.clone()),
                (7, view(inputs.shadow_map)),
                (8, sampler(inputs.shadow_sampler)),
                (9, headers.as_entire_binding()),
                (10, columns.as_entire_binding()),
                (20, view(inputs.environment)),
                (21, sampler(inputs.environment_sampler)),
                (24, view(&inputs.cloud_noise.texture)),
                (25, sampler(&inputs.cloud_noise.sampler)),
            ],
        )
    }

    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let shown = inputs.shown;
        let header = |place: &usize| {
            let header = shown.headers.iter().find(|(object, _)| object == place);
            header.map_or_else(Header::default, |(_, header)| *header)
        };
        let headers: Vec<_> = inputs.places.iter().map(header).collect();
        let size = |buffer: &wgpu::Buffer, each: usize| buffer.size() as usize / each;
        if size(&self.columns, 12) < shown.columns.len()
            || size(&self.headers, size_of::<Header>()) < headers.len()
        {
            *self = Self::new(device, self.pipeline.clone(), inputs);
        }
        queue.write_buffer(&self.headers, 0, bytemuck::cast_slice(&headers));
        if self.number != shown.number {
            self.number = shown.number;
            queue.write_buffer(&self.columns, 0, bytemuck::cast_slice(&shown.columns));
        }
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
        for (index, header) in (0..inputs.data.water_count).zip(&headers) {
            if header.is_all == 0 {
                pass.draw(0..SIDE * SIDE * 6, index..index + 1);
            }
            if let Some(squares) = header.squares() {
                pass.draw(0..squares * 6, GRIDS + index..GRIDS + index + 1);
            }
        }
    }
}
