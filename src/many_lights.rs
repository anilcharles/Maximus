//! Many Lights: every lamp casts shadows, at a price that hardly depends on how many there are.
//!
//! Each pixel follows one ray to one lamp, which it picks by how brightly it shines there. Earlier
//! frames and neighbouring pixels turn that into smooth shadows. Where very many lamps overlap, a pixel
//! only looks at some of them, mostly at those that rays reached close by in the frame before. Needs ray
//! queries.

use glam::UVec2;
use wgpu::{BufferUsages, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    rays::World,
    renderer::{CLUSTERS, HDR_FORMAT},
    scene::Light,
    scene_data::SceneData,
};

/// How often the result is blurred, each time with pixels twice as far apart.
const BLURS: u32 = 4;
/// How many frames in a row a picture needs before its shadows are smooth.
pub const SETTLES_AFTER: u32 = 24;

/// How many lamps are chosen for each block of the view, and remembered for each tile of `TILE` x `TILE`
/// pixels. Must match common.wgsl.
const CHOICES: u32 = 64;
const LAMPS_PER_TILE: u32 = 16;
const TILE: u32 = 8;
/// If more lamps than this reach one place, pixels only look at some of them.
const CROWD: usize = 256;

/// Whether many lamps overlap somewhere, going by where some of them are.
pub fn is_crowded(lights: &[Light], time: f32) -> bool {
    if lights.len() <= CROWD {
        return false;
    }
    let lights: Vec<_> = lights.iter().map(|light| light.at(time)).collect();
    let step = lights.len().div_ceil(64);
    lights.iter().step_by(step).any(|one| {
        let reaches = |light: &&Light| light.position.distance(one.position) < light.range;
        lights.iter().filter(reaches).count() > CROWD
    })
}

pub struct Pipelines {
    choices: wgpu::ComputePipeline,
    lists: wgpu::ComputePipeline,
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
        let gap = |step: u32| [1 << step, u32::from(step + 1 == BLURS), 0, 0];
        let whole = |label, source| {
            let module = gfx::shader(device, label, source);
            gfx::compute_pipeline(device, label, &module, "main")
        };
        Self {
            choices: whole("lamp choices", include_str!("shaders/lamp_choices.wgsl")),
            lists: whole("lamp lists", include_str!("shaders/lamp_lists.wgsl")),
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
    /// The lamps' light that arrives, for the lighting to read.
    pub light: TextureView,
    size: UVec2,
    new_part: TextureView,
    /// Which lamp the ray of each pixel reached.
    reached: TextureView,
    /// What its result is multiplied with in the end.
    whole: TextureView,
    known_lamps: wgpu::Buffer,
    chosen: wgpu::Buffer,
    choices: wgpu::BindGroup,
    lists: wgpu::BindGroup,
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
        let usage = Usage::STORAGE_BINDING;
        let format = wgpu::TextureFormat::R32Uint;
        let reached = gfx::texture(device, "reached lamps", size.into(), format, usage);
        let buffer = |label, count: u32, bytes: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(count) * bytes,
                usage: BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let tiles = size.map(|side| side.div_ceil(TILE)).element_product();
        let known_lamps = buffer("known lamps", tiles * LAMPS_PER_TILE, 4);
        let chosen = buffer("chosen lamps", CLUSTERS * CHOICES, 8);
        let whole = texture("whole lamp light");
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
                    (10, view(&whole)),
                ],
            )
        };
        // The last blur writes to `light`, so the first one goes to the same or to the other.
        let place = |step: usize| (BLURS as usize - 1 - step) % 2;
        let first_blur = [0, 1].map(|turn| blur(0, &known[turn], &blurred[place(0)], turn));
        let other_blurs = [0, 1].map(|turn| {
            (1..BLURS as usize)
                .map(|step| blur(step, &blurred[place(step - 1)], &blurred[place(step)], turn))
                .collect()
        });
        let [light, _] = blurred;
        let lists = gfx::bind(
            device,
            &pipelines.lists.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, view(&reached)),
                (2, known_lamps.as_entire_binding()),
            ],
        );
        Self {
            rays: bind_rays(
                device,
                pipelines,
                inputs,
                [&new_part, &reached, &whole],
                [&known_lamps, &chosen],
            ),
            choices: bind_choices(device, pipelines, inputs, &chosen),
            lists,
            light,
            size,
            new_part,
            reached,
            whole,
            known_lamps,
            chosen,
            accumulate,
            first_blur,
            other_blurs,
            turn: 0,
        }
    }

    /// Call when what `inputs` holds are new ones, or the pipeline is.
    pub fn bind_again(&mut self, device: &wgpu::Device, pipelines: &Pipelines, inputs: Inputs) {
        let buffers = [&self.known_lamps, &self.chosen];
        let outputs = [&self.new_part, &self.reached, &self.whole];
        self.rays = bind_rays(device, pipelines, inputs, outputs, buffers);
        self.choices = bind_choices(device, pipelines, inputs, &self.chosen);
    }

    /// Call when the surfaces are drawn and the lamps sorted, and before the lighting. `is_crowded` has
    /// to be what the shaders know too.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        is_crowded: bool,
        profiler: &mut Option<&mut Profiler>,
    ) {
        self.turn = 1 - self.turn;
        let turn = self.turn;
        let size = self.size.into();
        if is_crowded {
            // Groups of 64 blocks in a row, as for clusters.wgsl.
            let (pipeline, count) = (&pipelines.choices, (CLUSTERS / 8, 1));
            gfx::compute(
                encoder,
                profiler,
                "lamp choices",
                pipeline,
                &self.choices,
                count,
            );
        }
        let tiles = self.size.map(|side| side.div_ceil(TILE)).into();
        gfx::compute(
            encoder,
            profiler,
            "lamp rays",
            &pipelines.rays,
            &self.rays,
            size,
        );
        if is_crowded {
            let (pipeline, bindings) = (&pipelines.lists, &self.lists);
            gfx::compute(encoder, profiler, "lamp lists", pipeline, bindings, tiles);
        }
        let mut run = |name, pipeline, bindings| {
            gfx::compute(encoder, profiler, name, pipeline, bindings, size);
        };
        let smooth = "lamp denoiser";
        run(smooth, &pipelines.accumulate, &self.accumulate[turn]);
        run(smooth, &pipelines.smooth, &self.first_blur[turn]);
        for bindings in &self.other_blurs[turn] {
            run(smooth, &pipelines.smooth, bindings);
        }
    }
}

fn bind_choices(
    device: &wgpu::Device,
    pipelines: &Pipelines,
    inputs: Inputs,
    chosen: &wgpu::Buffer,
) -> wgpu::BindGroup {
    gfx::bind(
        device,
        &pipelines.choices.get_bind_group_layout(0),
        &[
            (0, inputs.frame_buffer.as_entire_binding()),
            (1, inputs.data.lights.as_entire_binding()),
            (2, inputs.clusters.as_entire_binding()),
            (3, chosen.as_entire_binding()),
        ],
    )
}

fn bind_rays(
    device: &wgpu::Device,
    pipelines: &Pipelines,
    inputs: Inputs,
    [output, reached, whole]: [&TextureView; 3],
    [known_lamps, chosen]: [&wgpu::Buffer; 2],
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
            (15, known_lamps.as_entire_binding()),
            (16, view(&inputs.gbuffer[2])),
            (17, view(reached)),
            (18, chosen.as_entire_binding()),
            (19, view(whole)),
            (23, data.uvs.as_entire_binding()),
            (24, view(&data.colors)),
            (25, view(&data.values)),
            (26, wgpu::BindingResource::Sampler(&data.image_sampler)),
            (27, data.parameters.as_entire_binding()),
        ],
    )
}
