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
pub const LEVELS: usize = 5;
/// How far apart the probes of each grid are, in meters.
const SPACING: [f32; LEVELS] = [0.6, 1.8, 5.4, 16.2, 48.6];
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
/// With demand, how many probes are lit in a frame, and after an edit.
const CHOSEN: [u32; 2] = [PER_FRAME / 4, PER_FRAME];
/// A scene with more objects than this gets a quarter of `CHOSEN` in each frame, because rays take
/// much longer to find their way through it. Light then follows changes later.
const MANY_OBJECTS: u32 = 200_000;
/// Such a scene only lights probes in every so many frames, and as many more at once. Few rays keep only a
/// little of the graphics card busy, and everything then waits for the one that takes longest, so more
/// of them at once take about as long as a few.
pub const GAP: u32 = 4;
/// With demand, how many earlier frames still count: while something moves, and otherwise.
const REMEMBERED_FRAMES: [u32; 2] = [12, 720];
/// With demand, for how many frames an edit is new. The picture needs few of the widest grids, so this is
/// less than all of them in turn.
const EDITED_CHOICES: u32 = 36;
/// With demand, how many earlier times always count: after an edit, and otherwise.
const LEAST_REMEMBERED: [u32; 2] = [1, 3];
/// The directions that the picture asks a probe for: a tile of light without its edge.
const ASKED: u32 = (LIGHT_TILE - 2) * (LIGHT_TILE - 2);
/// If more seconds than this pass between two frames, the light counts as edited.
const LONGEST_STEP: f32 = 0.5;

/// What shaders need to read the probes.
pub struct Textures {
    pub light: wgpu::TextureView,
    pub distance: wgpu::TextureView,
    pub states: wgpu::Buffer,
    /// How much the picture depends on each probe. See `Demand`.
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
            demand: storage(device, "probe demand", probes * ASKED, 4),
        }
    }
}

/// `count` things of so many `bytes`, which start out as zeros.
fn storage(device: &wgpu::Device, label: &str, count: u32, bytes: u32) -> wgpu::Buffer {
    let size = u64::from(count) * u64::from(bytes);
    gfx::empty_buffer(device, label, size, BufferUsages::STORAGE)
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
    /// Which probes to light, and how that was decided. See probe_plan.wgsl.
    plan: wgpu::Buffer,
}

pub struct Probes {
    pub textures: Textures,
    buffers: Buffers,
    /// What follows the rays, and then what takes in what they found.
    pipelines: [wgpu::ComputePipeline; 4],
    /// The code of the materials that the first of them knows.
    graphs: String,
    steps: [Step; 4],
    /// Only once it was asked for.
    demand: Option<Demand>,
    /// The next turn follows the demand.
    by_demand: bool,
    /// Lights none in this frame, and for how many it was so. See `GAP`.
    rests: bool,
    waited: u32,
    /// The next probes to light.
    turn: u32,
    /// The moment that the probes were last lit for. `None` if the scene was edited.
    lit: Option<f32>,
    /// Which lights were on in the last turn.
    lights: Option<Settings>,
    /// For how many more frames an edit is still new to some probes.
    edited: u32,
    /// The same while the picture decides which are lit.
    edited_choices: u32,
}

/// What the probes are bound to, besides their own things.
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    pub data: &'a SceneData,
    /// Its objects have to be placed before the probes are lit.
    pub world: &'a World,
    pub frame_buffer: &'a wgpu::Buffer,
    pub sampler: &'a wgpu::Sampler,
    /// The HDRI of the sky.
    pub panorama: &'a Panorama,
}

impl Probes {
    /// Only call this if `World::is_possible`.
    pub fn new(device: &wgpu::Device, scene: &Scene, inputs: Inputs) -> Self {
        let size = |tile| (COLUMNS * tile, PROBES / COLUMNS * tile);
        let textures = Textures::new(device, size(LIGHT_TILE), size(DISTANCE_TILE), PROBES);
        let known = |tile| storage(device, "known by probes", PROBES * tile * tile, 16);
        let buffers = Buffers {
            rays: storage(device, "probe rays", PER_FRAME * RAYS, 32),
            known_light: known(LIGHT_TILE),
            known_distance: known(DISTANCE_TILE),
            plan: storage(device, "probe plan", PROBES * (ASKED + 2) + PER_FRAME, 4),
        };
        let graphs = scene.graphs.shader_code();
        let pipelines = create_pipelines(device, &graphs, false);
        let steps = create_steps(device, &pipelines, &textures, &buffers, inputs, false);
        Self {
            textures,
            buffers,
            pipelines,
            graphs,
            steps,
            demand: None,
            by_demand: false,
            rests: false,
            waited: 0,
            turn: 0,
            lit: None,
            lights: None,
            // The first light has not bounced yet, so it should soon be forgotten.
            edited: (FIRST_ROUNDS - 2) * TURNS,
            edited_choices: 0,
        }
    }

    /// Call when the renderer has an edited version of the scene. What the probes know stays,
    /// and is soon forgotten.
    pub fn scene_changed(
        &mut self,
        device: &wgpu::Device,
        scene: &Scene,
        inputs: Inputs,
        edit: Edit,
    ) {
        // Other graphs never leave everything kept.
        let graphs = scene.graphs.shader_code();
        if self.graphs != graphs {
            self.pipelines[0] = trace_pipeline(device, &graphs, false);
            if let Some(demand) = &mut self.demand {
                demand.pipelines[0] = trace_pipeline(device, &graphs, true);
            }
            self.graphs = graphs;
        }
        if edit != Edit::Kept {
            let (textures, buffers) = (&self.textures, &self.buffers);
            self.steps = create_steps(device, &self.pipelines, textures, buffers, inputs, false);
            if let Some(demand) = &mut self.demand {
                let pipelines = &demand.pipelines;
                demand.steps = create_steps(device, pipelines, textures, buffers, inputs, true);
            }
        }
        self.outdate();
    }

    /// Prepares for turns that follow the demand.
    pub fn prepare_demand(&mut self, device: &wgpu::Device, inputs: Inputs) {
        let (textures, buffers) = (&self.textures, &self.buffers);
        let graphs = &self.graphs;
        self.demand
            .get_or_insert_with(|| Demand::new(device, graphs, textures, buffers, inputs));
    }

    /// What is known is old.
    fn outdate(&mut self) {
        self.lit = None;
        self.edited = EDITED_ROUNDS * TURNS;
        self.edited_choices = EDITED_CHOICES;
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
            .lit
            .is_some_and(|lit| (time - lit).abs() > LONGEST_STEP);
        let mut lights = settings.path_traced();
        // They only change how the light is shown.
        lights.switch("film", false);
        lights.switch("autoexposure", false);
        if jumped || self.lights != Some(lights) {
            self.outdate();
        }
        self.lights = Some(lights);
        self.lit = Some(time);
    }

    /// Call when a frame doesn't use the probes, so that they know that they are out of date.
    pub fn pause(&mut self) {
        self.lights = None;
    }

    /// How many frames to light the probes for before the first picture.
    pub fn first_turns(&self) -> u32 {
        match self.turn {
            0 => FIRST_ROUNDS * TURNS,
            _ => 0,
        }
    }

    /// What the shaders need to know about the next probes to light, if the picture decides which.
    /// Call this only after the first turns, and after `prepare_demand`.
    /// With many `objects`, only every `gap`th call lights some.
    pub fn next_choice(&mut self, still: bool, objects: u32, gap: u32) -> [u32; 4] {
        self.by_demand = true;
        let has_many = objects > MANY_OBJECTS;
        let gap = match has_many && self.edited_choices == 0 {
            true => gap.clamp(1, GAP),
            false => 1,
        };
        self.waited += 1;
        self.rests = self.waited < gap;
        if self.rests {
            return [0; 4];
        }
        self.waited = 0;
        let edited = usize::from(self.edited_choices > 0);
        self.edited_choices = self.edited_choices.saturating_sub(1);
        self.edited = self.edited.saturating_sub(1);
        let remembered = REMEMBERED_FRAMES[usize::from(still && edited == 0)];
        let chosen = match has_many {
            true => CHOSEN[edited] / 4 * gap,
            false => CHOSEN[edited],
        };
        let least = LEAST_REMEMBERED[1 - edited];
        [gap, chosen, remembered / gap, least]
    }

    /// What the shaders need to know about the next probes to light.
    pub fn next_turn(&mut self, still: bool) -> [u32; 4] {
        (self.by_demand, self.rests) = (false, false);
        let remembered = match (self.edited, still) {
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

    /// Lights the probes whose turn it is, and with `by_demand` chooses them first.
    pub fn update(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>) {
        if self.rests {
            return;
        }
        let demand = self.demand.as_ref().filter(|_| self.by_demand);
        let (choosing, steps) = match demand {
            Some(demand) => (&demand.choosing[..], &demand.steps),
            None => (&[][..], &self.steps),
        };
        for step in choosing.iter().chain(steps) {
            let (pipeline, bindings) = (&step.pipeline, &step.bindings);
            gfx::compute(encoder, profiler, step.name, pipeline, bindings, step.size);
        }
    }
}

/// Lights the probes that the picture depends on most, instead of all in turn, with fewer rays. How
/// and why: docs/research/demand-driven-light-probes.pdf.
struct Demand {
    /// What decides which probes are lit.
    choosing: [Step; 2],
    /// Like those of `Probes`.
    pipelines: [wgpu::ComputePipeline; 4],
    steps: [Step; 4],
}

impl Demand {
    fn new(
        device: &wgpu::Device,
        graphs: &str,
        textures: &Textures,
        buffers: &Buffers,
        inputs: Inputs,
    ) -> Self {
        let module = gfx::shader(
            device,
            "probe plan",
            include_str!("shaders/probe_plan.wgsl"),
        );
        let plan = (29, buffers.plan.as_entire_binding());
        let step = |name, entry, size, resources: &[(u32, wgpu::BindingResource)]| {
            let pipeline = gfx::compute_pipeline(device, name, &module, entry);
            create_step(
                device,
                name,
                &pipeline,
                size,
                inputs.frame_buffer,
                resources,
            )
        };
        let choosing = [
            // The shader has groups of 64 in a row, instead of 8 x 8.
            step(
                "gather demand",
                "gather",
                (PROBES / 8, 1),
                &[
                    (3, textures.states.as_entire_binding()),
                    (4, buffers.known_light.as_entire_binding()),
                    (28, textures.demand.as_entire_binding()),
                    plan.clone(),
                ],
            ),
            step("choose probes", "choose", (1, 1), &[plan]),
        ];
        let pipelines = create_pipelines(device, graphs, true);
        let steps = create_steps(device, &pipelines, textures, buffers, inputs, true);
        Self {
            choosing,
            pipelines,
            steps,
        }
    }
}

/// Asks the probes for what a picture needs.
pub fn demand_pipeline(device: &wgpu::Device) -> wgpu::ComputePipeline {
    let module = gfx::shader(device, "probe demand", DEMAND);
    gfx::compute_pipeline(device, "probe demand", &module, "main")
}

const DEMAND: &str = concat!(
    include_str!("shaders/probe_demand.wgsl"),
    include_str!("shaders/probe_asking.wgsl")
);
const TRACE: [&str; 2] = [
    concat!(
        include_str!("shaders/probe_trace.wgsl"),
        include_str!("shaders/probe_turns.wgsl"),
        "fn pass_demand_on(probe: u32, direction: vec3f, surface: Surface) {}\n"
    ),
    concat!(
        include_str!("shaders/probe_trace.wgsl"),
        include_str!("shaders/probe_choice.wgsl"),
        include_str!("shaders/probe_asking.wgsl"),
        include_str!("shaders/probe_bounces.wgsl")
    ),
];
const UPDATE: [&str; 2] = [
    concat!(
        include_str!("shaders/probe_update.wgsl"),
        include_str!("shaders/probe_turns.wgsl")
    ),
    concat!(
        include_str!("shaders/probe_update.wgsl"),
        include_str!("shaders/probe_choice.wgsl")
    ),
];

/// What follows the rays, and then what takes in what they found.
fn create_pipelines(
    device: &wgpu::Device,
    graphs: &str,
    by_demand: bool,
) -> [wgpu::ComputePipeline; 4] {
    let update = gfx::shader(device, "probes", UPDATE[usize::from(by_demand)]);
    let [light, distance, settle] = [
        ("probe light", "light"),
        ("probe distance", "distance_seen"),
        ("probe states", "settle"),
    ]
    .map(|(name, entry)| gfx::compute_pipeline(device, name, &update, entry));
    let trace = trace_pipeline(device, graphs, by_demand);
    [trace, light, distance, settle]
}

/// Follows the rays. `graphs` is the code of the materials with nodes.
fn trace_pipeline(device: &wgpu::Device, graphs: &str, by_demand: bool) -> wgpu::ComputePipeline {
    let source = TRACE[usize::from(by_demand)];
    let module = gfx::shader_with(device, "probe rays", graphs, source);
    gfx::compute_pipeline(device, "probe rays", &module, "main")
}

fn create_step(
    device: &wgpu::Device,
    name: &'static str,
    pipeline: &wgpu::ComputePipeline,
    size: (u32, u32),
    frame_buffer: &wgpu::Buffer,
    resources: &[(u32, wgpu::BindingResource)],
) -> Step {
    let layout = pipeline.get_bind_group_layout(0);
    let mut all = vec![(0, frame_buffer.as_entire_binding())];
    all.extend_from_slice(resources);
    Step {
        name,
        bindings: gfx::bind(device, &layout, &all),
        pipeline: pipeline.clone(),
        size,
    }
}

fn create_steps(
    device: &wgpu::Device,
    [trace, light, distance, settle]: &[wgpu::ComputePipeline; 4],
    textures: &Textures,
    buffers: &Buffers,
    Inputs {
        data,
        world,
        frame_buffer,
        sampler,
        panorama,
    }: Inputs,
    by_demand: bool,
) -> [Step; 4] {
    let plan = by_demand.then(|| (29, buffers.plan.as_entire_binding()));
    let asked = by_demand.then(|| (28, textures.demand.as_entire_binding()));
    let step = |name, pipeline, size, resources: &[(u32, wgpu::BindingResource)]| {
        let all: Vec<_> = resources.iter().cloned().chain(plan.clone()).collect();
        create_step(device, name, pipeline, size, frame_buffer, &all)
    };
    let found = (1, buffers.rays.as_entire_binding());
    let states = (2, textures.states.as_entire_binding());
    let followed: Vec<_> = [
        (8, buffers.rays.as_entire_binding()),
        (13, view(&textures.light)),
        (14, view(&textures.distance)),
        (15, textures.states.as_entire_binding()),
        (16, wgpu::BindingResource::Sampler(sampler)),
        (20, view(&panorama.view)),
        (21, wgpu::BindingResource::Sampler(&panorama.sampler)),
    ]
    .into_iter()
    .chain(world.bindings(data))
    .chain(asked)
    .collect();
    [
        step("probe rays", trace, (RAYS, PER_FRAME), &followed),
        step(
            "probe light",
            light,
            (LIGHT_TILE, LIGHT_TILE * PER_FRAME),
            &[
                found.clone(),
                states.clone(),
                (3, buffers.known_light.as_entire_binding()),
                (4, view(&textures.light)),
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
            ],
        ),
        // The shader has groups of 64 in a row, instead of 8 x 8.
        step("probe states", settle, (PER_FRAME / 8, 1), &[found, states]),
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
    fn every_way_to_light_the_probes_can_be_read() {
        let graphs = crate::materials::Graphs::default().shader_code();
        for source in [DEMAND].iter().chain(&TRACE).chain(&UPDATE) {
            let extra = if source.contains("//#use rays") {
                &graphs
            } else {
                ""
            };
            let source = gfx::full_source(extra, source);
            if let Err(error) = wgpu::naga::front::wgsl::parse_str(&source) {
                panic!("{}", error.emit_to_string(&source));
            }
        }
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
