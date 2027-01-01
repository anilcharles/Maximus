//! Shadows for every lamp, at a price that hardly depends on how many there are.
//!
//! Each pixel follows one ray to one lamp, which it picks by how brightly it shines there. Earlier
//! frames and neighbouring pixels turn that into smooth shadows. Needs ray queries.

use glam::UVec2;
use wgpu::{BufferUsages, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    rays::World,
    renderer::HDR_FORMAT,
    scene_data::SceneData,
};

/// How often the result is blurred, each time with pixels twice as far apart.
const BLURS: u32 = 4;
/// How many frames in a row a picture needs before its shadows are smooth.
pub const SETTLES_AFTER: u32 = 24;

pub struct Pipelines {
    rays: wgpu::ComputePipeline,
    /// The code of the materials that it knows.
    graphs: String,
    accumulate: wgpu::ComputePipeline,
    smooth: wgpu::ComputePipeline,
    gaps: Vec<wgpu::Buffer>,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, graphs: String) -> Self {
        let source = include_str!("shaders/lamp_denoise.wgsl");
        let module = gfx::shader(device, "lamp denoiser", source);
        let gap = |step: u32| [1 << step, 0, 0, 0];
        Self {
            rays: rays_pipeline(device, &graphs),
            graphs,
            accumulate: gfx::compute_pipeline(device, "accumulate", &module, "accumulate"),
            smooth: gfx::compute_pipeline(device, "smooth", &module, "smooth_part"),
            gaps: (0..BLURS)
                .map(|step| gfx::buffer(device, "gap", &[gap(step)], BufferUsages::UNIFORM))
                .collect(),
        }
    }

    /// Call when the scene can have other graphs.
    pub fn graphs_replaced(&mut self, device: &wgpu::Device, graphs: String) {
        if self.graphs != graphs {
            self.rays = rays_pipeline(device, &graphs);
            self.graphs = graphs;
        }
    }
}

fn rays_pipeline(device: &wgpu::Device, graphs: &str) -> wgpu::ComputePipeline {
    let source = include_str!("shaders/lamp_rays.wgsl");
    let module = gfx::shader_with(device, "lamp rays", graphs, source);
    gfx::compute_pipeline(device, "lamp rays", &module, "main")
}

/// What it reads.
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    pub data: &'a SceneData,
    pub world: &'a World,
    pub frame_buffer: &'a wgpu::Buffer,
    pub clusters: &'a wgpu::Buffer,
    pub views: &'a wgpu::BindingResource<'a>,
    pub gbuffer: &'a [TextureView; 3],
    pub depth: &'a TextureView,
    pub traits: &'a TextureView,
}

pub struct ManyLights {
    /// The part of the lamps' light that arrives, for the lighting to read.
    pub part: TextureView,
    size: UVec2,
    new_part: TextureView,
    rays: wgpu::BindGroup,
    /// Two of each, which take turns: one is written while the other holds the frame before.
    accumulate: [wgpu::BindGroup; 2],
    first_blur: [wgpu::BindGroup; 2],
    /// These need to know the surfaces, which also take turns.
    other_blurs: [Vec<wgpu::BindGroup>; 2],
    turn: usize,
}

impl ManyLights {
    pub fn new(device: &wgpu::Device, pipelines: &Pipelines, size: UVec2, inputs: Inputs) -> Self {
        let texture = |label| {
            let usage = Usage::STORAGE_BINDING;
            gfx::texture(device, label, size.into(), HDR_FORMAT, usage)
        };
        let new_part = texture("lamp rays");
        let known = [texture("known lamp light"), texture("known lamp light")];
        let surfaces = [texture("known surfaces"), texture("known surfaces")];
        let blurred = [texture("blurred lamp light"), texture("blurred lamp light")];
        let frame = (0, inputs.frame_buffer.as_entire_binding());
        let accumulate = [0, 1].map(|turn: usize| {
            gfx::bind(
                device,
                &pipelines.accumulate.get_bind_group_layout(0),
                &[
                    frame.clone(),
                    (1, view(&inputs.gbuffer[1])),
                    (2, view(inputs.depth)),
                    (3, view(&inputs.gbuffer[2])),
                    (4, view(&new_part)),
                    (5, view(&known[1 - turn])),
                    (6, view(&surfaces[1 - turn])),
                    (7, view(&known[turn])),
                    (8, view(&surfaces[turn])),
                ],
            )
        });
        let blur = |step: usize, from: &TextureView, to: &TextureView, turn: usize| {
            gfx::bind(
                device,
                &pipelines.smooth.get_bind_group_layout(0),
                &[
                    frame.clone(),
                    (5, view(from)),
                    (6, view(&surfaces[turn])),
                    (7, view(to)),
                    (9, pipelines.gaps[step].as_entire_binding()),
                ],
            )
        };
        // The last blur writes to `part`, so the first one goes to the same or to the other.
        let place = |step: usize| (BLURS as usize - 1 - step) % 2;
        let first_blur = [0, 1].map(|turn| blur(0, &known[turn], &blurred[place(0)], turn));
        let other_blurs = [0, 1].map(|turn| {
            (1..BLURS as usize)
                .map(|step| blur(step, &blurred[place(step - 1)], &blurred[place(step)], turn))
                .collect()
        });
        let [part, _] = blurred;
        Self {
            rays: bind_rays(device, pipelines, inputs, &new_part),
            part,
            size,
            new_part,
            accumulate,
            first_blur,
            other_blurs,
            turn: 0,
        }
    }

    /// Call when what `inputs` holds are new ones, or the pipeline is.
    pub fn bind_again(&mut self, device: &wgpu::Device, pipelines: &Pipelines, inputs: Inputs) {
        self.rays = bind_rays(device, pipelines, inputs, &self.new_part);
    }

    /// Call when the surfaces are drawn and the lamps sorted, and before the lighting.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        profiler: &mut Option<&mut Profiler>,
    ) {
        self.turn = 1 - self.turn;
        let turn = self.turn;
        let size = self.size.into();
        let mut run = |name, pipeline, bindings| {
            gfx::compute(encoder, profiler, name, pipeline, bindings, size);
        };
        run("lamp rays", &pipelines.rays, &self.rays);
        let smooth = "lamp denoiser";
        run(smooth, &pipelines.accumulate, &self.accumulate[turn]);
        run(smooth, &pipelines.smooth, &self.first_blur[turn]);
        for bindings in &self.other_blurs[turn] {
            run(smooth, &pipelines.smooth, bindings);
        }
    }
}

fn bind_rays(
    device: &wgpu::Device,
    pipelines: &Pipelines,
    inputs: Inputs,
    output: &TextureView,
) -> wgpu::BindGroup {
    let Inputs { data, world, .. } = inputs;
    gfx::bind(
        device,
        &pipelines.rays.get_bind_group_layout(0),
        &[
            (0, inputs.frame_buffer.as_entire_binding()),
            (1, world.tlas.as_binding()),
            (2, data.objects.as_entire_binding()),
            (3, data.materials.as_entire_binding()),
            (4, world.meshes.as_entire_binding()),
            (5, data.vertices.as_entire_binding()),
            (6, data.indices.as_entire_binding()),
            (7, data.lights.as_entire_binding()),
            (8, view(&inputs.gbuffer[0])),
            (9, view(&inputs.gbuffer[1])),
            (10, view(inputs.depth)),
            (11, inputs.clusters.as_entire_binding()),
            (12, view(output)),
            (13, inputs.views.clone()),
            (14, view(inputs.traits)),
            (23, data.uvs.as_entire_binding()),
            (24, view(&data.colors)),
            (25, view(&data.values)),
            (26, wgpu::BindingResource::Sampler(&data.image_sampler)),
            (27, data.parameters.as_entire_binding()),
        ],
    )
}
