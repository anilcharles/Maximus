//! Works out the materials of solid things after everything is drawn, once for each pixel that shows
//! one. While triangles are drawn, a material runs for whole groups of four pixels at the edges of each
//! triangle, which is often several times for each pixel where triangles are small. So those triangles
//! only leave a note of which object is there, and which way it faces. That works for materials that
//! only need to know where in the scene they are, such as those of a landscape.

use wgpu::{BindGroup, RenderPipeline, TextureView};

use crate::{
    gfx,
    materials::Graphs,
    renderer::{gbuffer_formats, gbuffer_source},
    scene_data::{Batch, SceneData},
};

/// Notes can't tell more objects apart. See `OBJECTS_PER_NOTE` in gbuffer.wgsl.
const MOST_OBJECTS: u32 = 1900 * 2048;

pub struct Apart {
    /// Draws the triangles.
    pub later: RenderPipeline,
    finish: RenderPipeline,
}

/// True if the material of everything in a batch can be worked out later.
pub fn fits(batch: &Batch, graphs: &Graphs) -> bool {
    !batch.cutout && !batch.two_sided && graphs.is_placed(batch.graph)
}

pub fn is_needed(data: &SceneData, graphs: &Graphs) -> bool {
    // What is pressed into soft ground also changes where it is.
    !graphs.soft
        && data.object_count <= MOST_OBJECTS
        && data.batches.iter().any(|batch| fits(batch, graphs))
}

/// The G-buffer's shader with what works the materials out, which leaves how things moved alone.
pub fn source(graphs: &Graphs) -> String {
    let source = gbuffer_source(graphs);
    let is_kept = |line: &&str| !line.contains("motion: vec2f") && !line.contains("out.motion =");
    let lines: Vec<&str> = source.lines().filter(is_kept).collect();
    lines.join("\n") + "\n" + include_str!("shaders/apart.wgsl")
}

impl Apart {
    /// `later` is the pipeline of the G-buffer with `fs_later`.
    pub fn new(device: &wgpu::Device, graphs: &Graphs, later: RenderPipeline) -> Self {
        // Without the code of other materials, which would make all of them slower.
        let code = graphs.code_of(|graph| graphs.is_placed(graph));
        let module = gfx::shader_with(device, "materials apart", &code, &source(graphs));
        let mut targets: Vec<Option<wgpu::ColorTargetState>> = gbuffer_formats(graphs, false)
            .into_iter()
            .map(|format| Some(format.into()))
            .collect();
        targets[2] = None;
        let finish = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("materials apart"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_picture"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_apart"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { later, finish }
    }

    pub fn bind(
        &self,
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        notes: &TextureView,
        depth: &TextureView,
    ) -> BindGroup {
        let mut resources = vec![
            (0, frame_buffer.as_entire_binding()),
            (1, data.objects.as_entire_binding()),
            (2, data.materials.as_entire_binding()),
            (8, data.parameters.as_entire_binding()),
            (10, gfx::view(notes)),
            (11, gfx::view(depth)),
        ];
        resources.extend(data.image_bindings([5, 6, 7]));
        gfx::bind(device, &self.finish.get_bind_group_layout(0), &resources)
    }

    pub fn finish(&self, pass: &mut wgpu::RenderPass, bindings: &BindGroup) {
        pass.set_pipeline(&self.finish);
        pass.set_bind_group(0, bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}
