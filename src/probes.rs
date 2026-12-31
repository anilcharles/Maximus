//! Light that bounces: points around the camera that know how much light arrives there from every
//! side.
//!
//! Every frame follows rays from some of the probes, and adds what they find to what the probes
//! knew before. So the light follows when a lamp, the sun or an object moves, a moment later.

use glam::{IVec3, Vec3, Vec4};
use wgpu::{BufferUsages, TextureUsages};

use crate::{
    environment::Panorama,
    gfx::{self, view},
    profiler::Profiler,
    rays::World,
    renderer::HDR_FORMAT,
    scene::Scene,
    scene_data::{Edit, SceneData},
    settings::Settings,
};

/// The grids around the camera. Must match `PROBE_LEVELS` in common.wgsl.
pub const LEVELS: usize = 3;
/// How far apart the probes of each grid are, in meters.
const SPACING: [f32; LEVELS] = [0.6, 1.8, 5.4];
/// The probes of a grid along x, y and z. Powers of two. Must match the shaders, like all below.
const COUNT: IVec3 = IVec3::new(16, 8, 16);
const PROBES: u32 = (COUNT.x * COUNT.y * COUNT.z) as u32 * LEVELS as u32;
const COLUMNS: u32 = 128;
const LIGHT_TILE: u32 = 8;
const DISTANCE_TILE: u32 = 16;
const RAYS: u32 = 64;

/// How many probes are lit in a frame. All of them take `TURNS` frames.
const PER_FRAME: u32 = 512;
const TURNS: u32 = PROBES / PER_FRAME;
/// How many times all probes are lit before the first picture, so that light has bounced.
const FIRST_ROUNDS: u32 = 5;
/// How many earlier times still count: after an edit, while something moves, and otherwise. More
/// is smoother, and less follows a change sooner.
const REMEMBERED: [u32; 3] = [1, 8, 60];
/// How many times all probes are lit after an edit before they remember more again.
const EDITED_ROUNDS: u32 = 3;
/// If more seconds than this pass between two frames, the light counts as edited.
const LONGEST_STEP: f32 = 0.5;

/// How the probes are lit, for experiments.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    /// How many probes are lit in a frame, up to `PER_FRAME`.
    pub budget: u32,
    /// 1: where the picture asks for it. 2: towards where it asks for it. 4: more where it is
    /// noisy. 8: also for light that bounces more than once.
    pub demand: u32,
    /// How many earlier times count while something moves, or frames if `demand` has 1.
    pub memory: u32,
    /// Instead of all that, lights everything this many times for every picture.
    pub exact: u32,
}

pub static PLAN: std::sync::Mutex<Plan> = std::sync::Mutex::new(Plan {
    budget: PER_FRAME,
    demand: 0,
    memory: REMEMBERED[1],
    exact: 0,
});

fn plan() -> Plan {
    *PLAN.lock().unwrap()
}

/// Whether the picture decides where the rays go.
pub fn asks() -> bool {
    plan().demand > 0
}

/// What shaders need to read the probes.
pub struct Textures {
    pub light: wgpu::TextureView,
    pub distance: wgpu::TextureView,
    pub states: wgpu::Buffer,
    /// What the picture asks of the probes.
    pub demand: wgpu::Buffer,
}

impl Textures {
    /// Stands in for the probes until they are needed.
    pub fn empty(device: &wgpu::Device) -> Self {
        Self::new(device, (1, 1), (1, 1), 1)
    }

    fn new(device: &wgpu::Device, light: (u32, u32), distance: (u32, u32), probes: u32) -> Self {
        let texture = |label, size| {
            gfx::texture(
                device,
                label,
                size,
                HDR_FORMAT,
                TextureUsages::STORAGE_BINDING,
            )
        };
        Self {
            light: texture("probe light", light),
            distance: texture("probe distance", distance),
            states: storage(device, "probe states", probes, 16),
            demand: storage(device, "probe demand", probes * 36, 4),
        }
    }
}

/// Starts out as zeros.
fn storage(device: &wgpu::Device, label: &str, count: u32, bytes: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: u64::from(count) * u64::from(bytes),
        usage: BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

struct Step {
    name: &'static str,
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    size: (u32, u32),
}

/// The buffers that only the probes use. They stay when the scene is edited.
struct Buffers {
    rays: wgpu::Buffer,
    /// Exact copies of the textures, which can't be read and written at once.
    known_light: wgpu::Buffer,
    known_distance: wgpu::Buffer,
    plan: wgpu::Buffer,
}

pub struct Probes {
    pub textures: Textures,
    buffers: Buffers,
    world: World,
    /// What follows the rays, and then what takes in what they found.
    pipelines: [wgpu::ComputePipeline; 7],
    /// The code of the materials that the first of them knows.
    graphs: String,
    steps: [Step; 7],
    /// The next probes to light.
    turn: u32,
    /// The moment that the objects were last placed for. `None` if the scene was edited.
    placed: Option<f32>,
    /// Which lights were on in the last turn.
    lights: Option<Settings>,
    /// For how many more frames an edit is still new to some probes.
    edited: u32,
}

/// What the probes are bound to, besides their own things.
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub sampler: &'a wgpu::Sampler,
    /// The HDRI of the sky.
    pub panorama: &'a Panorama,
}

impl Probes {
    /// Only call this if `World::is_possible`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, inputs: Inputs) -> Self {
        let size = |tile| (COLUMNS * tile, PROBES / COLUMNS * tile);
        let textures = Textures::new(device, size(LIGHT_TILE), size(DISTANCE_TILE), PROBES);
        let world = World::new(device, queue, scene, inputs.data);
        let known = |tile| storage(device, "known by probes", PROBES * tile * tile, 16);
        let buffers = Buffers {
            rays: storage(device, "probe rays", PER_FRAME * RAYS, 32),
            known_light: known(LIGHT_TILE),
            known_distance: known(DISTANCE_TILE),
            plan: storage(
                device,
                "probe plan",
                PROBES * 38 + PER_FRAME * (1 + 3 * RAYS),
                4,
            ),
        };
        let graphs = scene.graphs.shader_code();
        let update = gfx::shader(device, "probes", include_str!("shaders/probe_update.wgsl"));
        let pipelines = [
            ("probe light", &update, "light"),
            ("probe distance", &update, "distance_seen"),
            ("probe states", &update, "settle"),
        ]
        .map(|(name, module, entry)| gfx::compute_pipeline(device, name, module, entry));
        let [light, distance, settle] = pipelines;
        let planning = gfx::shader(device, "plan", include_str!("shaders/probe_plan.wgsl"));
        let [gather, choose, aim] = ["gather", "choose", "aim"]
            .map(|entry| gfx::compute_pipeline(device, entry, &planning, entry));
        let trace = trace_pipeline(device, &graphs);
        let pipelines = [trace, light, distance, settle, gather, choose, aim];
        let steps = create_steps(device, &pipelines, &textures, &buffers, &world, inputs);
        Self {
            textures,
            buffers,
            world,
            pipelines,
            graphs,
            steps,
            turn: 0,
            placed: None,
            lights: None,
            // The first light has not bounced yet, so it should soon be forgotten.
            edited: (FIRST_ROUNDS - 2) * TURNS,
        }
    }

    /// Call when the renderer has an edited version of the scene. What the probes know stays,
    /// and is soon forgotten.
    pub fn scene_changed(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        inputs: Inputs,
        edit: Edit,
    ) {
        self.world.edit(device, queue, scene, inputs.data, edit);
        // Other graphs never leave everything kept.
        let graphs = scene.graphs.shader_code();
        if self.graphs != graphs {
            self.pipelines[0] = trace_pipeline(device, &graphs);
            self.graphs = graphs;
        }
        if edit != Edit::Kept {
            let (textures, buffers) = (&self.textures, &self.buffers);
            self.steps = create_steps(
                device,
                &self.pipelines,
                textures,
                buffers,
                &self.world,
                inputs,
            );
        }
        self.outdate();
    }

    /// Everything has to be placed again, and what is known is old.
    fn outdate(&mut self) {
        self.placed = None;
        self.edited = EDITED_ROUNDS * TURNS;
    }

    /// Lights all probes many times again before the next picture, as the first time.
    pub fn restart(&mut self) {
        self.turn = 0;
        self.edited = (FIRST_ROUNDS - 2) * TURNS;
    }

    /// Call before every turn with everything besides the scene that decides how much light there is.
    pub fn follow(&mut self, settings: Settings, time: f32) {
        // Playing goes on in small steps. Stopping goes back to the start at once.
        let jumped = self
            .placed
            .is_some_and(|placed| (time - placed).abs() > LONGEST_STEP);
        let lights = settings.path_traced();
        if jumped || self.lights != Some(lights) {
            self.outdate();
        }
        self.lights = Some(lights);
    }

    /// Call when a frame doesn't use the probes, so that they know that they are out of date.
    pub fn pause(&mut self) {
        self.lights = None;
    }

    /// How many frames to light the probes for before the first picture.
    pub fn first_turns(&self) -> u32 {
        match self.turn {
            _ if plan().exact > 0 => plan().exact * TURNS,
            0 => FIRST_ROUNDS * TURNS,
            _ => 0,
        }
    }

    /// What the shaders need to know about the next probes to light.
    pub fn next_turn(&mut self, still: bool) -> [u32; 4] {
        let plan = plan();
        // The first light comes to all probes in the same way.
        let first_rounds = self.turn < FIRST_ROUNDS * TURNS;
        if !first_rounds && plan.exact == 0 {
            self.edited = self.edited.saturating_sub(1);
            let first = self.turn * plan.budget % PROBES;
            self.turn += 1;
            return [first, plan.budget, plan.memory, plan.demand];
        }
        let remembered = match (self.edited, still) {
            (0, _) if plan.exact > 0 => 100_000,
            (0, true) => REMEMBERED[2],
            (0, false) => REMEMBERED[1],
            _ => REMEMBERED[0],
        };
        self.edited = self.edited.saturating_sub(1);
        let first = self.turn % TURNS * PER_FRAME;
        // Never 0 again, or it would be the first.
        self.turn = self.turn % (TURNS * 1000) + 1;
        [first, PER_FRAME, remembered, 0]
    }

    /// Lets rays hit the objects where they are at `time`.
    pub fn place(&mut self, encoder: &mut wgpu::CommandEncoder, scene: &Scene, time: f32) {
        let moves = || {
            !scene.changing_materials.is_empty()
                || scene.objects.iter().any(|object| object.motion.is_some())
        };
        if self.placed.is_none_or(|placed| placed != time && moves()) {
            let only_moving = self.placed.is_some();
            self.world.place(encoder, scene, time, only_moving);
        }
        self.placed = Some(time);
    }

    pub fn update(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>) {
        let demand = plan().demand > 0 && self.turn > FIRST_ROUNDS * TURNS;
        let planning = match plan().demand {
            _ if !demand => &[],
            // The last step aims the rays.
            wishes if wishes & 2 != 0 => &self.steps[4..],
            _ => &self.steps[4..6],
        };
        for step in planning.iter().chain(&self.steps[..4]) {
            let (pipeline, bindings) = (&step.pipeline, &step.bindings);
            gfx::compute(encoder, profiler, step.name, pipeline, bindings, step.size);
        }
    }
}

/// Follows the rays. `graphs` is the code of the materials with nodes.
fn trace_pipeline(device: &wgpu::Device, graphs: &str) -> wgpu::ComputePipeline {
    let source = include_str!("shaders/probe_trace.wgsl");
    let module = gfx::shader_with(device, "probe rays", graphs, source);
    gfx::compute_pipeline(device, "probe rays", &module, "main")
}

fn create_steps(
    device: &wgpu::Device,
    [trace, light, distance, settle, gather, choose, aim]: &[wgpu::ComputePipeline; 7],
    textures: &Textures,
    buffers: &Buffers,
    world: &World,
    Inputs {
        data,
        frame_buffer,
        sampler,
        panorama,
    }: Inputs,
) -> [Step; 7] {
    let step = |name,
                pipeline: &wgpu::ComputePipeline,
                size,
                resources: &[(u32, wgpu::BindingResource)]| {
        let layout = pipeline.get_bind_group_layout(0);
        let mut all = vec![(0, frame_buffer.as_entire_binding())];
        all.extend_from_slice(resources);
        Step {
            name,
            bindings: gfx::bind(device, &layout, &all),
            pipeline: pipeline.clone(),
            size,
        }
    };
    let found = (1, buffers.rays.as_entire_binding());
    let states = (2, textures.states.as_entire_binding());
    let ready = (5, buffers.plan.as_entire_binding());
    let planned = (2, buffers.plan.as_entire_binding());
    [
        step(
            "probe rays",
            trace,
            (RAYS, PER_FRAME),
            &[
                (1, world.tlas.as_binding()),
                (2, data.objects.as_entire_binding()),
                (3, data.materials.as_entire_binding()),
                (4, world.meshes.as_entire_binding()),
                (5, data.vertices.as_entire_binding()),
                (6, data.indices.as_entire_binding()),
                (7, data.lights.as_entire_binding()),
                (8, buffers.rays.as_entire_binding()),
                (28, textures.demand.as_entire_binding()),
                (29, buffers.plan.as_entire_binding()),
                (13, view(&textures.light)),
                (14, view(&textures.distance)),
                (15, textures.states.as_entire_binding()),
                (16, wgpu::BindingResource::Sampler(sampler)),
                (23, data.uvs.as_entire_binding()),
                (24, view(&data.colors)),
                (25, view(&data.values)),
                (26, wgpu::BindingResource::Sampler(&data.image_sampler)),
                (27, data.parameters.as_entire_binding()),
                (20, view(&panorama.view)),
                (21, wgpu::BindingResource::Sampler(&panorama.sampler)),
            ],
        ),
        step(
            "probe light",
            light,
            (LIGHT_TILE, LIGHT_TILE * PER_FRAME),
            &[
                found.clone(),
                states.clone(),
                (3, buffers.known_light.as_entire_binding()),
                (4, view(&textures.light)),
                ready.clone(),
            ],
        ),
        step(
            "probe distance",
            distance,
            (DISTANCE_TILE, DISTANCE_TILE * PER_FRAME),
            &[
                found.clone(),
                states.clone(),
                (3, buffers.known_distance.as_entire_binding()),
                (4, view(&textures.distance)),
                ready.clone(),
            ],
        ),
        // The shader has groups of 64 in a row, instead of 8 x 8.
        step(
            "probe states",
            settle,
            (PER_FRAME / 8, 1),
            &[found, states, ready],
        ),
        step(
            "gather demand",
            gather,
            (PROBES / 8, 1),
            &[
                (1, textures.demand.as_entire_binding()),
                planned.clone(),
                (3, textures.states.as_entire_binding()),
                (4, buffers.known_light.as_entire_binding()),
            ],
        ),
        step(
            "choose probes",
            choose,
            (1, 1),
            std::slice::from_ref(&planned),
        ),
        step(
            "aim rays",
            aim,
            (PER_FRAME, 1),
            std::slice::from_ref(&planned),
        ),
    ]
}

/// The first cell of each grid around a camera, and how large the cells are.
pub fn levels(camera: Vec3) -> [Vec4; LEVELS] {
    SPACING.map(|spacing| {
        let first = (camera / spacing).round().as_ivec3() - COUNT / 2;
        first.as_vec3().extend(spacing)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_probe_gets_its_turn() {
        // As `probe_in_turn` in the shaders.
        let mut seen = vec![false; PROBES as usize];
        for turn in 0..PROBES {
            seen[(turn * 2477 % PROBES) as usize] = true;
        }
        assert!(seen.iter().all(|seen| *seen));
        assert_eq!(TURNS * PER_FRAME, PROBES);
    }

    #[test]
    fn the_camera_is_in_the_middle_of_every_grid() {
        for camera in [Vec3::ZERO, Vec3::new(-7.3, 1.8, 123.4)] {
            for level in levels(camera) {
                let middle = (level.truncate() + COUNT.as_vec3() / 2.0) * level.w;
                assert!((middle - camera).abs().max_element() <= level.w * 0.5 + 1e-4);
            }
        }
    }
}
