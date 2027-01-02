//! Draws a scene with `wgpu`.
//!
//! A frame starts by listing what can be seen, and drawing the sun's shadow. Then it draws what
//! each pixel shows (the G-buffer), and lights it. The result is made larger with the help of
//! earlier frames, and turned into colors for the screen.

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Mat4, UVec2, Vec2, Vec3, Vec4, vec2};
use wgpu::{TextureFormat as Format, TextureUsages as Usage};

use crate::{
    air::{self, Air, CloudNoise},
    apart::{self, Apart},
    camera::{Camera, NEAR},
    cloth::Breeze,
    decals::{self, Decals},
    dlss::{self, Between, Dlss, Moved},
    environment::Panorama,
    exposure::{self, Exposure, Meter},
    film,
    gfx::{self, view},
    glass::{self, Glass},
    gpu::Gpu,
    idle::{Facts, Idle},
    impostors::{self, Impostors},
    lamp_shadows::{self, FACES, LampShadows},
    lens::{self, Lens},
    many_lights::{self, ManyLights},
    materials::Graphs,
    mesh::Vertex,
    occlusion::{self, Pyramid},
    particles::{self, Particles},
    probes::{self, Probes},
    profiler::Profiler,
    rays::{Detail, World},
    reflections::{self, Reflections},
    scene::{Scene, Sky},
    scene_data::{Batch, Edit, Keeping, SceneData},
    settings::{Settings, TECHNIQUES},
    shadows::{self, Cascade, Shadows},
    sky::Look,
    streaming,
    subsurface::{self, Subsurface},
    tracks::Marks,
    upscaler::{self, Upscaler},
    virtual_shadows::{self, VirtualShadows},
    virtual_textures::{WANTED_FORMAT, Wanted},
    virtualized_geometry::{self, SmallTriangles, VirtualizedGeometry},
    visibility::{self, Visibility},
    voxels::{self, VoxelTrees},
    water::{self, Water},
    weather::{self, Roofs, Wetting},
};

pub const MOTION_FORMAT: Format = Format::Rg16Float;
/// For the camera, 1 is closest and 0 is where nothing is, which floats are most exact for.
pub const DEPTH_FORMAT: Format = Format::Depth32Float;
/// Light before the tone mapper, which has no upper limit.
pub const HDR_FORMAT: Format = Format::Rgba16Float;
/// Color, normal and motion. Glow follows in `HDR_FORMAT` if a material has some, and then what
/// only some materials have in `TRAITS_FORMAT`. Must match
/// `FragmentOutput` in gbuffer.wgsl.
const GBUFFER_FORMATS: [Format; 3] = [Format::Rgba8UnormSrgb, Format::Rgba16Float, MOTION_FORMAT];
/// Two whole numbers, for `pack_traits` in common.wgsl.
const TRAITS_FORMAT: Format = Format::Rg32Uint;
/// The blocks that the view is cut into to sort lamps. Must match `CLUSTERS` in common.wgsl.
pub const CLUSTERS: u32 = 40 * 23 * 24;
/// Half the angle that the sun covers in the sky, in radians.
const SUN_RADIUS: f32 = 0.004_65;
/// How often a picture is drawn, at most, to find the parts of images it needs before it is shown,
/// and how often in a row nothing may be missing before that ends. A pixel only asks for one part.
const MOST_TILE_ROUNDS: u32 = 300;
const COMPLETE_TILE_ROUNDS: u32 = 4;

/// Must match `Frame` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FrameUniform {
    view_projection: Mat4,
    inverse_view_projection: Mat4,
    previous_view_projection: Mat4,
    view: Mat4,
    slopes: Vec4,
    jitter: Vec4,
    camera_position: Vec4,
    sun_direction: Vec4,
    sun_color: Vec4,
    zenith: Vec4,
    horizon: Vec4,
    sky_irradiance: [Vec4; 9],
    map: Vec4,
    size: Vec4,
    probe_levels: [Vec4; probes::LEVELS],
    probe_turn: [u32; 4],
    light_count: u32,
    settings: u32,
    number: u32,
    pub sample: u32,
    shadowed_lamps: [u32; lamp_shadows::LAMPS],
    has_history: u32,
    longest: u32,
    previous_jitter: Vec4,
    air: Vec4,
    wind: Vec4,
    look: [Vec4; 3],
    lens: Vec4,
    weather: Vec4,
    /// See `Frame::savings` in common.wgsl.
    savings: Vec4,
}

impl FrameUniform {
    /// From the world to the screen, and back.
    pub fn screen(&self) -> [Mat4; 2] {
        [self.view_projection, self.inverse_view_projection]
    }

    /// Only what drawing surfaces takes, for a square picture.
    pub fn plain(view_projection: Mat4, from: Vec3, size: f32) -> Self {
        Self {
            view_projection,
            inverse_view_projection: view_projection.inverse(),
            previous_view_projection: view_projection,
            camera_position: from.extend(1.0),
            size: Vec4::new(size, size, 1.0 / size, 1.0 / size),
            ..Self::zeroed()
        }
    }
}

/// Ways to do less that look about the same. Only changed to compare.
#[derive(Clone, Copy, PartialEq)]
pub struct Savings {
    /// A part of the sun's shadow map keeps what it has when it moves.
    pub shadows: bool,
    /// How many texels of that map a plant, or anything else that is no ground, may be wrong by.
    pub shadow_error: f32,
    /// The same for the ground, as the camera sees it, in halves of a pixel that is drawn. Its material
    /// takes longest, and runs for whole groups of four pixels at the edges of each triangle.
    pub ground_error: f32,
    /// The materials of a landscape are worked out after everything is drawn. See apart.rs.
    pub apart: bool,
    /// See `probes::GAP`.
    pub light_gap: u32,
}

impl Default for Savings {
    fn default() -> Self {
        Self {
            shadows: true,
            shadow_error: 4.0,
            ground_error: 1.0,
            apart: true,
            light_gap: probes::GAP,
        }
    }
}

/// The sun's shadow map. Its distant parts take turns: each is drawn in every second frame, and stays
/// as it was in between. So does every part while nothing in it changes.
#[derive(Clone, Copy)]
struct FarShadows {
    /// The view from the sun of every part, and the size of its texels, as it was last drawn.
    views: [Cascade; shadows::CASCADES],
    /// Which parts this frame draws.
    drawn: [bool; shadows::CASCADES],
    /// Which parts show everything where it is now. One that waits for its turn may not.
    fresh: [bool; shadows::CASCADES],
    /// How far the parts that only need something new at their edges moved.
    moved: [Option<IVec2>; shadows::CASCADES],
    camera: Camera,
    time: f32,
    settings: Settings,
    savings: Savings,
    /// `Renderer::edits` then.
    edits: u32,
}

/// What to draw.
#[derive(Clone, Copy, PartialEq)]
pub struct Frame {
    pub camera: Camera,
    pub time: f32,
    pub settings: Settings,
    /// Lines on the floor, to see where things are while editing.
    pub grid: bool,
}

/// True if the camera was put somewhere else instead of moving there. What it saw before is no help then,
/// and blending from it would smear. `step` is how far it moved for the frame before.
fn is_cut(before: &Camera, now: &Camera, step: f32) -> bool {
    const FAR: f32 = 10.0;
    /// One that already flies fast over a landscape can go on, and get faster.
    const FASTER: f32 = 4.0;
    /// The cosine of 45 degrees.
    const TURNED: f32 = 0.707;
    before.position.distance(now.position) > FAR.max(step * FASTER)
        || before.film().dot(now.film()) < TURNED
}

/// What the previous frame looked like, to know how far everything moved.
#[derive(Clone, Copy)]
struct Previous {
    camera: Camera,
    view_projection: Mat4,
    /// As in `FrameUniform`.
    jitter: Vec2,
    time: f32,
    /// `Renderer::edits` then.
    edits: u32,
}

/// The textures as large as the picture, and what depends on them.
struct Targets {
    /// The size that everything is drawn at. The finished picture can be larger.
    size: UVec2,
    /// The settings that these were made for.
    settings: Settings,
    /// Which images some of these read.
    images: wgpu::TextureView,
    /// Whether `lighting` reads the probes, or what stands in for them.
    /// Which probes it is bound to: see `Shared::probes_made`.
    probes_made: u32,
    /// The same for the shadows of lamps.
    has_lamp_shadows: bool,
    /// What makes the picture larger, and the result.
    upscaler: Option<(Upscales, wgpu::TextureView)>,
    gbuffer: [wgpu::TextureView; 3],
    depth: wgpu::TextureView,
    /// The light that materials give off. Only a single pixel if none does.
    glow: wgpu::TextureView,
    /// What only some materials have: see `pack_traits` in common.wgsl. A single pixel if none does.
    traits: wgpu::TextureView,
    /// The tiles of images that each pixel asks for, with virtual texturing.
    wanted: Option<Wanted>,
    hdr: wgpu::TextureView,
    occlusion: wgpu::TextureView,
    gtao: wgpu::BindGroup,
    blur: wgpu::BindGroup,
    lighting: wgpu::BindGroup,
    /// What asks the probes for light. Only once it is needed.
    demand: Option<wgpu::BindGroup>,
    /// Made when it is first needed. See apart.rs.
    notes: Option<wgpu::TextureView>,
    /// Only while they are on.
    reflections: Option<Reflections>,
    /// Only while they are on, and possible.
    many_lights: Option<ManyLights>,
    /// Only with fog that light shines through.
    air: Option<Air>,
    /// Only if there are some in the scene.
    decals: Option<Decals>,
    /// Only if something is wet or has snow on it.
    wetting: Option<Wetting>,
    /// The light that `subsurface` spreads.
    matte: wgpu::TextureView,
    subsurface: Option<Subsurface>,
    /// The same as for `decals`.
    water: Option<Water>,
    glass: Option<Glass>,
    /// Only with occlusion culling.
    pyramid: Option<Pyramid>,
    /// Only with virtual shadow maps.
    sun: Option<virtual_shadows::Target>,
    /// Whether `reflections` and `many_lights` know the previous picture.
    has_history: bool,
    /// Stands in for `reflections` and `many_lights`.
    nothing_known: wgpu::TextureView,
    tonemap: Shown,
    lens: Option<Lens>,
    exposure: Exposure,
    grid: wgpu::BindGroup,
}

/// The same picture for a screen that gets brighter than the white of a page.
struct Brighter {
    /// The usual one that it is made with.
    output: wgpu::TextureView,
    picture: wgpu::TextureView,
    white: f32,
    tonemap: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
}

/// What makes a small picture large.
enum Upscales {
    MetalFx(Upscaler),
    /// Only if it is asked for.
    Dlss(Box<dlss::Scaler>),
    /// Where there is none of these, or once MetalFX can't be used any more.
    Own(upscaler::Own),
}

/// Without the sun or its shadows, there is nothing for virtual shadow maps to do.
fn wants_virtual_shadows(settings: Settings) -> bool {
    ["sun", "shadows", "virtualshadows"]
        .iter()
        .all(|name| settings.has(name))
}

/// What is drawn of the surfaces that the camera sees.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Everything, or with occlusion culling, what the last frame showed.
    Seen,
    /// The rest, with occlusion culling.
    Late,
    /// Everything, and also the sides that face away. For path tracing, which has every mesh.
    FromBehind,
}

/// Everything for another picture of the same scene, drawn next to the main one. Changing places
/// with it takes no time.
pub struct Side {
    targets: Targets,
    output_size: UVec2,
    previous: Option<Previous>,
    step: f32,
    /// Each picture needs its own, because the places of its samples depend on it.
    number: u32,
}

impl Side {
    /// Call when the scene changed, because this picture isn't drawn again and again. Otherwise
    /// mirrors in it would go on showing what was there before.
    pub fn forget_history(&mut self) {
        self.targets.has_history = false;
    }
}

/// A picture that can be put on the screen.
pub struct Shown {
    lit: film::Shown,
    meter: Meter,
}

/// A world for rays that is more detailed than needed goes after this many frames.
const TOO_FINE: u32 = 30;

/// What stays the same when the size of the picture changes.
struct Shared {
    /// Set when the graphics card gave up on a frame. See `Upscaler::has_failed`.
    metal_fx_failed: bool,
    dlss: Option<Dlss>,
    data: SceneData,
    panorama: Panorama,
    frame_buffer: wgpu::Buffer,
    visibility: Visibility,
    shadows: Shadows,
    /// Takes next to no memory until it is first needed.
    lamp_shadows: LampShadows,
    clusters: wgpu::Buffer,
    cluster_pipeline: wgpu::ComputePipeline,
    cluster_bindings: wgpu::BindGroup,
    gtao_pipeline: wgpu::ComputePipeline,
    blur_pipeline: wgpu::ComputePipeline,
    /// Only made where MetalFX and DLSS are missing or not used.
    upscale_pipeline: std::sync::OnceLock<wgpu::ComputePipeline>,
    /// Only for DLSS.
    sky_motion: std::sync::OnceLock<wgpu::RenderPipeline>,
    lighting_pipeline: wgpu::ComputePipeline,
    film: film::Pipelines,
    exposure: exposure::Pipelines,
    /// Made when it is first needed.
    lens: Option<lens::Pipelines>,
    grid_pipeline: wgpu::RenderPipeline,
    grid_layout: wgpu::BindGroupLayout,
    reflection_table: wgpu::TextureView,
    linear_sampler: wgpu::Sampler,
    /// Made when they are first needed.
    probes: Option<Probes>,
    /// Only once it is needed.
    demand_pipeline: Option<wgpu::ComputePipeline>,
    /// How many times there were new probes, to notice what is still bound to the ones before. More than one
    /// picture shares them.
    probes_made: u32,
    no_probes: probes::Textures,
    /// The same.
    reflections: Option<reflections::Pipelines>,
    /// Only while they follow rays too.
    reflection_rays: Option<reflections::Rays>,
    many_lights: Option<many_lights::Pipelines>,
    /// What rays can hit, for the probes, `many_lights` and `reflection_rays`.
    world: Option<World>,
    /// For how many frames in a row it was more detailed than they need.
    too_fine: u32,
    /// Made when it is first switched on.
    virtualized: Option<VirtualizedGeometry>,
    /// The same.
    impostors: Option<Impostors>,
    voxels: Option<VoxelTrees>,
    virtual_shadows: Option<VirtualShadows>,
    occlusion: Option<occlusion::Pipelines>,
    air: Option<air::Pipelines>,
    /// Hardly anything until fog and clouds are switched on.
    cloud_noise: CloudNoise,
}

impl Shared {
    /// What the probes are bound to, once there is something that rays can hit.
    fn probe_inputs(&self) -> Option<probes::Inputs<'_>> {
        Some(probes::Inputs {
            data: &self.data,
            world: self.world.as_ref()?,
            frame_buffer: &self.frame_buffer,
            sampler: &self.linear_sampler,
            panorama: &self.panorama,
        })
    }

    /// Changes the probes, if there are any.
    fn with_probes(&mut self, change: impl FnOnce(&mut Probes, probes::Inputs)) {
        // They are taken out, because the inputs borrow everything else.
        if let Some(mut probes) = self.probes.take() {
            if let Some(inputs) = self.probe_inputs() {
                change(&mut probes, inputs);
            }
            self.probes = Some(probes);
        }
    }
}

/// Draws a scene with the techniques of `Settings`, step by step: see `draw_once`.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub scene: Scene,
    /// The last sky and its light, which takes a while to add up.
    sky_irradiance: Option<([Vec3; 2], [Vec3; 3])>,
    shared: Shared,
    /// For meshes seen from the front only, for those seen from both sides, and for those with
    /// holes, which are also seen from both sides.
    gbuffer_pipelines: [wgpu::RenderPipeline; 3],
    gbuffer_bindings: [wgpu::BindGroup; 3],
    /// Made when a material fits, with what its triangles are drawn with.
    apart: Option<Apart>,
    /// For this frame. See apart.rs.
    apart_bindings: Option<[wgpu::BindGroup; 2]>,
    /// Made when there is something that makes some.
    particles: Option<Particles>,
    /// Made when it is first wanted.
    subsurface_pipeline: Option<wgpu::RenderPipeline>,
    /// Made when something is see-through, for its material's nodes.
    glass_pipelines: Option<glass::Pipelines>,
    /// Made when there is some water.
    water_pipeline: Option<wgpu::RenderPipeline>,
    /// Made when there are some decals.
    decal_pipeline: Option<wgpu::RenderPipeline>,
    /// Made when something is wet or has snow on it.
    weather_pipeline: Option<wgpu::RenderPipeline>,
    /// What is above the ground. Only then, and with rays.
    roofs: Option<Roofs>,
    /// Only for the window.
    brighter: Option<Brighter>,
    /// What is pressed into soft ground.
    pub marks: Marks,
    /// The picture gets used to other light slowly. For the window, because everything else shows
    /// single pictures.
    pub takes_time: bool,
    /// Whether automatic exposure is on, and when the last picture was drawn.
    measures: bool,
    shown_at: Option<std::time::Instant>,
    targets: Targets,
    output_size: UVec2,
    /// In place of `detail_of_images`.
    #[cfg(test)]
    image_pixel: Option<f32>,
    previous: Option<Previous>,
    /// How far the camera moved for the last frame, in meters.
    step: f32,
    /// True once making up pictures went wrong.
    cant_make_up: bool,
    /// How the camera moved to the last picture, for making up some in between.
    moved: Option<Moved>,
    /// Made when pictures are first made up, for these sizes of the finished picture and of what is
    /// drawn. Nothing if that didn't work.
    generator: Option<([UVec2; 2], Option<dlss::Generator>)>,
    /// The number of the last picture that `generator` knows.
    made_up_at: Option<u32>,
    /// Whether that was right before the one that was drawn last.
    follows: bool,
    number: u32,
    /// What the scene has for techniques to work on.
    facts: Facts,
    /// The techniques that would do nothing in the last frame of the window, and why.
    pub idle: Vec<Idle>,
    /// The techniques that had something to do since the scene was edited, as in `Settings::bits`.
    needed: u64,
    /// Techniques are only switched to measure them, which isn't remembered in `needed`.
    pub is_trying: bool,
    /// Nothing is drawn where the sky would be.
    hides_sky: bool,
    /// How many times the scene was edited.
    edits: u32,
    /// The wind, and where the last frame was seen from.
    breeze: Breeze,
    /// See `is_crowded`. Unknown after an edit.
    crowded: Option<bool>,
    /// The same in the previous frame.
    was_crowded: bool,
    /// Whether the picture glows, which takes smaller versions of it.
    glows: bool,
    /// How this frame draws the sun's shadow.
    planned_shadows: Option<FarShadows>,
    /// What the shadow map holds. `None` if any part of it has to be drawn again.
    known_shadows: Option<FarShadows>,
    /// Only switched off to compare.
    pub savings: Savings,
    /// Whether this frame draws clusters instead of whole meshes.
    clustered: bool,
    /// It was to do so, but clusters are still made.
    makes_clusters: bool,
    /// Whether this frame draws impostors.
    flat: bool,
    /// Whether this frame draws distant leaves as voxels.
    voxelized: bool,
    /// The half a pixel of the last frame, as a length for each meter from the camera.
    detail: f32,
    /// One bit for each side of the lamps with shadow maps, if light goes there.
    lamp_sides: u32,
    /// Clusters and impostors are made in the background, and whole meshes are drawn until they are there.
    /// Otherwise a frame waits for them.
    pub builds_in_background: bool,
    /// Rays see characters bend a few at a time, and not all in every frame.
    pub bends_in_turns: bool,
    /// The same for the parts of images that can be seen: coarser ones are drawn at first. Otherwise
    /// the first picture waits for them.
    pub loads_in_background: bool,
    /// Rays need whole images. Keeps them, so that path tracing and drawing can take turns.
    pub keeps_whole_images: bool,
}

impl Renderer {
    /// `format` is what the finished picture is drawn to.
    pub fn new(gpu: &Gpu, scene: Scene, format: Format, size: UVec2) -> Self {
        Self::with_shadows(gpu, scene, format, size, shadows::SIZE)
    }

    /// For small pictures of single things: takes little memory, has no shadows, and leaves the
    /// picture transparent where nothing is.
    pub fn for_previews(gpu: &Gpu, scene: Scene, format: Format, size: UVec2) -> Self {
        Self {
            hides_sky: true,
            ..Self::with_shadows(gpu, scene, format, size, 1)
        }
    }

    fn with_shadows(
        gpu: &Gpu,
        scene: Scene,
        format: Format,
        size: UVec2,
        shadow_size: u32,
    ) -> Self {
        let device = &gpu.device;
        let data = SceneData::new(device, &gpu.queue, &scene);
        let mut panorama = Panorama::new(device);
        panorama.show(&gpu.queue, scene.environment.as_ref());
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let depth = gfx::texture_kind(wgpu::TextureSampleType::Depth);
        let uniform = gfx::buffer_kind(wgpu::BufferBindingType::Uniform);
        let grid_layout = gfx::fragment_layout(device, &[(0, uniform), (1, depth)]);
        let visibility = Visibility::new(device, &frame_buffer, &data);
        let shadows = Shadows::new(
            device,
            &frame_buffer,
            &data,
            &visibility,
            &scene.graphs,
            shadow_size,
        );
        let caster = &shadows.caster;
        let lamp_shadows =
            LampShadows::new(device, caster, &frame_buffer, &data, &visibility, false);
        let gbuffer_pipelines = create_gbuffer_pipelines(device, &scene.graphs, false);
        let compute = |label, source| {
            let module = gfx::shader(device, label, source);
            gfx::compute_pipeline(device, label, &module, "main")
        };
        let cluster_pipeline = compute("clusters", include_str!("shaders/clusters.wgsl"));
        let (clusters, cluster_bindings) =
            create_clusters(device, &cluster_pipeline, &frame_buffer, &data);
        let shared = Shared {
            metal_fx_failed: false,
            dlss: gpu.dlss.clone(),
            clusters,
            cluster_pipeline,
            cluster_bindings,
            gtao_pipeline: compute("gtao", include_str!("shaders/gtao.wgsl")),
            upscale_pipeline: Default::default(),
            sky_motion: Default::default(),
            blur_pipeline: compute("blur", include_str!("shaders/blur.wgsl")),
            lighting_pipeline: compute("lighting", include_str!("shaders/lighting.wgsl")),
            exposure: exposure::Pipelines::new(device),
            lens: None,
            film: film::Pipelines::new(device, format),
            grid_pipeline: create_grid_pipeline(device, &grid_layout, format),
            grid_layout,
            reflection_rays: None,
            reflection_table: create_reflection_table(gpu, &frame_buffer),
            linear_sampler,
            probes: None,
            demand_pipeline: None,
            probes_made: 0,
            reflections: None,
            many_lights: None,
            world: None,
            too_fine: 0,
            virtualized: None,
            impostors: None,
            voxels: None,
            virtual_shadows: None,
            occlusion: None,
            air: None,
            cloud_noise: CloudNoise::none(device),
            no_probes: probes::Textures::empty(device),
            data,
            panorama,
            frame_buffer,
            visibility,
            shadows,
            lamp_shadows,
        };
        let extra = Extra::of(&scene.graphs);
        Self {
            facts: Facts::of(&scene),
            idle: Vec::new(),
            needed: 0,
            is_trying: false,
            device: device.clone(),
            queue: gpu.queue.clone(),
            scene,
            sky_irradiance: None,
            gbuffer_bindings: bind_gbuffer(device, &gbuffer_pipelines, &shared),
            apart: None,
            apart_bindings: None,
            decal_pipeline: None,
            weather_pipeline: None,
            roofs: None,
            glass_pipelines: None,
            water_pipeline: None,
            subsurface_pipeline: None,
            particles: None,
            brighter: None,
            marks: Marks::default(),
            takes_time: false,
            measures: false,
            shown_at: None,
            gbuffer_pipelines,
            targets: Targets::new(device, &gpu.queue, size, Settings::NONE, &shared, extra),
            #[cfg(test)]
            image_pixel: None,
            output_size: size,
            shared,
            previous: None,
            step: 0.0,
            cant_make_up: false,
            moved: None,
            generator: None,
            made_up_at: None,
            follows: false,
            number: 0,
            hides_sky: false,
            edits: 0,
            breeze: Breeze::default(),
            crowded: None,
            was_crowded: false,
            glows: false,
            planned_shadows: None,
            known_shadows: None,
            savings: Savings::default(),
            clustered: false,
            makes_clusters: false,
            flat: false,
            voxelized: false,
            detail: 0.0,
            lamp_sides: 0,
            builds_in_background: false,
            bends_in_turns: false,
            loads_in_background: false,
            keeps_whole_images: false,
        }
    }

    /// False if `edit` would have to compile shaders for this scene, which takes a while.
    pub fn has_shaders_for(&self, scene: &Scene) -> bool {
        let (known, wanted) = (&self.scene.graphs, &scene.graphs);
        self.shared.data.shares_meshes_with(scene)
            && Extra::of(known) == Extra::of(wanted)
            && known.shader_code() == wanted.shader_code()
    }

    /// Changes to an edited version of the scene. Gives the scene back if it needs a new renderer,
    /// because it has nothing in common with the last one.
    pub fn edit(&mut self, scene: Scene, time: f32) -> Result<Edit, Box<Scene>> {
        let (device, shared) = (&self.device, &mut self.shared);
        if !shared.data.shares_meshes_with(&scene) {
            return Err(Box::new(scene));
        }
        let mut edit = shared
            .data
            .edit(device, &self.queue, &scene, time, &self.breeze);
        let old_scene = std::mem::replace(&mut self.scene, scene);
        (self.facts, self.needed) = (Facts::of(&self.scene), 0);
        let old = &old_scene.graphs;
        let graphs = &self.scene.graphs;
        let new_graphs = old.shader_code() != graphs.shader_code();
        let extra = Extra::of(graphs);
        let extra_changed = Extra::of(old) != extra;
        if extra_changed || new_graphs {
            self.gbuffer_pipelines = replace_pipelines(device, graphs, shared);
            self.apart = None;
            self.decal_pipeline = None;
            self.glass_pipelines = None;
            if edit == Edit::Kept {
                edit = Edit::Replaced;
            }
        }
        if !glass::meshes(&old_scene).eq(glass::meshes(&self.scene)) {
            self.targets.glass = None;
        }
        if extra_changed {
            [self.targets.glow, self.targets.traits] = extra.create(device, self.targets.size);
            self.targets.subsurface = None;
        }
        if let Some(world) = &mut shared.world {
            let edited = world.edit(device, &self.queue, &self.scene, &shared.data, edit);
            edit = edited;
        }
        if let Some(pipelines) = &mut shared.many_lights {
            pipelines.graphs_replaced(device, self.scene.graphs.shader_code());
        }
        if let Some(rays) = &mut shared.reflection_rays {
            rays.graphs_replaced(device, self.scene.graphs.shader_code());
        }
        self.edits = self.edits.wrapping_add(1);
        if let Some(particles) = &mut self.particles {
            particles.crowd.scene_changed();
        }
        self.crowded = None;
        shared.with_probes(|probes, inputs| {
            probes.scene_changed(device, &self.scene, inputs, edit);
        });
        if edit != Edit::Kept {
            self.targets.decals = None;
            self.targets.water = None;
            self.targets.glass = None;
            if let Some(virtualized) = &mut shared.virtualized {
                virtualized.objects_replaced(&self.scene);
            }
            let (data, frame_buffer) = (&shared.data, &shared.frame_buffer);
            (shared.visibility).objects_replaced(device, frame_buffer, data);
            (shared.shadows).objects_replaced(device, frame_buffer, data, &shared.visibility);
            let caster = &shared.shadows.caster;
            (shared.lamp_shadows).objects_replaced(
                device,
                caster,
                frame_buffer,
                data,
                &shared.visibility,
            );
            (shared.clusters, shared.cluster_bindings) =
                create_clusters(device, &shared.cluster_pipeline, frame_buffer, data);
            self.gbuffer_bindings = bind_gbuffer(device, &self.gbuffer_pipelines, shared);
            self.update_impostors(extra_changed);
            let (device, shared) = (&self.device, &self.shared);
            self.targets.lighting = self.targets.bind_lighting(device, shared);
            self.targets.bind_many_lights(device, shared);
            // Earlier frames don't show what was added, and still show what was removed.
            self.previous = None;
        } else {
            self.update_impostors(false);
        }
        if let Some(mut voxels) = self.shared.voxels.take() {
            let inputs = self.voxel_inputs();
            if extra_changed {
                voxels.replace_pipelines(&inputs);
            }
            voxels.scene_changed(&inputs);
            self.shared.voxels = Some(voxels);
        }
        if let Some(mut shadows) = self.shared.virtual_shadows.take() {
            let replaced = edit != Edit::Kept;
            shadows.scene_changed(&self.shadow_inputs(), &old_scene, replaced, new_graphs);
            self.shared.virtual_shadows = Some(shadows);
        }
        Ok(edit)
    }

    /// Gets the images ready that drawing with `settings` reads: whole ones, or their tiles.
    pub fn load_images(&mut self, settings: Settings) {
        let wanted = settings.has("virtualtexturing");
        let known = self.shared.data.virtual_textures.is_some();
        let tiles = wanted || known && self.keeps_whole_images;
        let whole = !wanted || self.keeps_whole_images;
        let (device, shared) = (&self.device, &mut self.shared);
        if !(shared.data).load_images(device, &self.queue, whole, tiles) {
            return;
        }
        if tiles != known {
            self.glass_pipelines = None;
            self.targets.glass = None;
            self.gbuffer_pipelines = replace_pipelines(device, &self.scene.graphs, shared);
            self.apart = None;
            self.update_impostors(true);
            if let Some(mut voxels) = self.shared.voxels.take() {
                voxels.replace_pipelines(&self.voxel_inputs());
                self.shared.voxels = Some(voxels);
            }
        }
        self.bind_images();
        self.shared.with_probes(|probes, inputs| {
            probes.scene_changed(&self.device, &self.scene, inputs, Edit::Replaced);
        });
        // Waits for the tiles of the next picture.
        self.previous = None;
    }

    /// Call when there are other images or tiles, for everything that draws with them. Nothing that a
    /// `Side` has a part in changes, so those stay as they are.
    fn bind_images(&mut self) {
        let (device, shared) = (&self.device, &mut self.shared);
        let (data, frame_buffer) = (&shared.data, &shared.frame_buffer);
        let (visibility, caster) = (&shared.visibility, &shared.shadows.caster);
        (shared.lamp_shadows).objects_replaced(device, caster, frame_buffer, data, visibility);
        (shared.shadows).objects_replaced(device, frame_buffer, data, visibility);
        if let Some(virtualized) = &mut shared.virtualized {
            virtualized.objects_replaced(&self.scene);
        }
        self.gbuffer_bindings = bind_gbuffer(device, &self.gbuffer_pipelines, shared);
        if let Some(mut shadows) = shared.virtual_shadows.take() {
            shadows.images_replaced(&self.shadow_inputs());
            self.shared.virtual_shadows = Some(shadows);
        }
    }

    /// Changes what of the meshes is in memory. Returns true if that is a change, which is like an
    /// edit that returned `Edit::ReplacedMeshes`.
    pub fn keep(&mut self, keeping: Keeping) -> bool {
        if self.shared.data.keeping() == keeping {
            return false;
        }
        self.shared.data.set_keeping(keeping);
        let empty = Scene::new("", |_| unreachable!("never drawn"), self.scene.path);
        let scene = std::mem::replace(&mut self.scene, empty);
        self.scene.graphs = scene.graphs.clone();
        let time = self.previous.map_or(0.0, |previous| previous.time);
        let edit = self.edit(scene, time);
        debug_assert!(matches!(edit, Ok(Edit::ReplacedMeshes)));
        true
    }

    /// Brings the detailed meshes that this frame needs, or some of them.
    fn stream_meshes(&mut self, frame: &Frame) {
        if !frame.settings.has("streaming") {
            return;
        }
        let shared = &mut self.shared;
        let view = streaming::View {
            position: frame.camera.position,
            detail: self.detail,
            time: frame.time,
        };
        let all = !self.builds_in_background;
        let moved = shared.data.stream(&self.queue, &self.scene, view, all);
        if moved.is_empty() {
            return;
        }
        shared.visibility.meshes_moved(&self.queue, &shared.data);
        self.known_shadows = None;
        if let Some(plan) = &mut self.planned_shadows {
            // This frame is planned already, so the next one draws all of it.
            plan.fresh = [false; shadows::CASCADES];
        }
        if let Some(shadows) = &mut shared.virtual_shadows {
            shadows.outdate_all();
        }
        if let Some(world) = &mut shared.world {
            world.meshes_moved(&self.device, &self.queue, &self.scene, &shared.data, &moved);
        }
    }

    /// Prepares for another picture. It has to be thrown away after `edit` returned
    /// anything else than `Edit::Kept`.
    pub fn side(&self, size: UVec2, settings: Settings) -> Side {
        Side {
            targets: Targets::new(
                &self.device,
                &self.queue,
                size,
                settings,
                &self.shared,
                Extra::of(&self.scene.graphs),
            ),
            output_size: size,
            previous: None,
            step: 0.0,
            number: 0,
        }
    }

    /// Draws the other picture from now on. The same call goes back to this one.
    pub fn swap(&mut self, side: &mut Side) {
        std::mem::swap(&mut self.targets, &mut side.targets);
        std::mem::swap(&mut self.output_size, &mut side.output_size);
        std::mem::swap(&mut self.previous, &mut side.previous);
        std::mem::swap(&mut self.step, &mut side.step);
        std::mem::swap(&mut self.number, &mut side.number);
        // Both draw to the same shadow map.
        self.known_shadows = None;
    }

    pub fn resize(&mut self, size: UVec2) {
        let settings = self.targets.settings;
        self.output_size = size;
        let extra = Extra::of(&self.scene.graphs);
        self.targets = Targets::new(
            &self.device,
            &self.queue,
            size,
            settings,
            &self.shared,
            extra,
        );
        self.previous = None;
        self.known_shadows = None;
    }

    /// Makes new textures if the picture should be drawn at a different size, and probes if they
    /// are needed for the first time.
    pub fn fit(&mut self, settings: Settings) {
        self.load_images(settings);
        if self.shown_for_each(settings) == 1 {
            // It takes hundreds of megabytes.
            self.generator = None;
        }
        let images = self.shared.data.colors.clone();
        if self.targets.images != images {
            // It may have been away as a `Side` while the images were replaced.
            self.targets.images = images;
            self.targets.decals = None;
            self.targets.glass = None;
            self.targets.bind_many_lights(&self.device, &self.shared);
        }
        let known = self.targets.settings;
        let [bounces, many_lights] =
            ["gi", "manylights"].map(|name| settings.has(name) && self.can_bounce_light());
        let many_lights = many_lights && settings.has("lights") && !self.scene.lights.is_empty();
        // Without lamps, it would only make the world for rays more detailed: at a lake in the mountains,
        // bounced light then took 50 ms longer, and gigabytes more.
        let mut settings = settings;
        settings.switch("manylights", many_lights);
        // The shadows of lamps show single leaves.
        let simple = bounces && settings.has("simpleleaves") && !many_lights;
        let has_weather = self.scene.graphs.weather;
        let traces = settings.has("reflections") && settings.has("rayreflections");
        let collides = (self.scene.particles_hit() || has_weather || traces)
            && World::is_possible(&self.device);
        // A picture without rays, such as the preview of a camera, leaves those of the others alone.
        let needs = bounces || many_lights;
        // What mirrors, and what falls from the sky, can do with less, but not with what stands in.
        let needed = match (many_lights, needs || !collides) {
            (false, true) => Detail::Rough,
            _ => Detail::Everything,
        };
        let known_world = self.shared.world.as_ref();
        // A detailed world makes bounced light slower and takes gigabytes in a large scene. But two
        // pictures can take turns, and only one of them may need it.
        let is_too_fine = needs && known_world.is_some_and(|known| known.detail() > needed);
        self.shared.too_fine = if is_too_fine {
            self.shared.too_fine + 1
        } else {
            0
        };
        let is_wrong = known_world
            .is_none_or(|known| needs && (known.detail() < needed || known.is_simple() != simple));
        if (needs || collides) && (is_wrong || self.shared.too_fine > TOO_FINE) {
            self.shared.too_fine = 0;
            let (device, queue) = (&self.device, &self.queue);
            let data = &self.shared.data;
            let world = World::new(device, queue, &self.scene, data, needed, simple);
            let shared = &mut self.shared;
            if let Some(probes) = &mut shared.probes {
                let inputs = probes::Inputs {
                    data: &shared.data,
                    world: &world,
                    frame_buffer: &shared.frame_buffer,
                    sampler: &shared.linear_sampler,
                    panorama: &shared.panorama,
                };
                probes.scene_changed(device, &self.scene, inputs, Edit::ReplacedMeshes);
            }
            shared.world = Some(world);
        }
        if many_lights && self.shared.many_lights.is_none() {
            let graphs = self.scene.graphs.shader_code();
            self.shared.many_lights = Some(many_lights::Pipelines::new(&self.device, graphs));
        }
        if bounces
            && self.shared.probes.is_none()
            && let Some(inputs) = self.shared.probe_inputs()
        {
            let probes = Probes::new(&self.device, &self.scene, inputs);
            self.shared.probes = Some(probes);
            self.shared.probes_made += 1;
        }
        let by_demand = bounces && settings.has("demandprobes");
        if by_demand {
            let shared = &mut self.shared;
            let pipeline = || probes::demand_pipeline(&self.device);
            shared.demand_pipeline.get_or_insert_with(pipeline);
            shared.with_probes(|probes, inputs| probes.prepare_demand(&self.device, inputs));
        }
        if settings.has("lampshadows") && !self.shared.lamp_shadows.is_on() {
            let shared = &mut self.shared;
            let (caster, data) = (&shared.shadows.caster, &shared.data);
            let (frame_buffer, visibility) = (&shared.frame_buffer, &shared.visibility);
            shared.lamp_shadows =
                LampShadows::new(&self.device, caster, frame_buffer, data, visibility, true);
        }
        let virtual_shadows = self.has_virtual_shadows(settings);
        if virtual_shadows && self.shared.virtual_shadows.is_none() {
            self.shared.virtual_shadows = Some(VirtualShadows::new(&self.shadow_inputs()));
        }
        let has_air = settings.has("volumetrics");
        if has_air && self.shared.air.is_none() {
            self.shared.air = Some(air::Pipelines::new(&self.device));
            self.shared.cloud_noise = CloudNoise::new(&self.device, &self.queue);
            let lighting = self.targets.bind_lighting(&self.device, &self.shared);
            self.targets.lighting = lighting;
        }
        let hides = settings.has("occlusion");
        if hides && self.shared.occlusion.is_none() {
            self.shared.occlusion = Some(occlusion::Pipelines::new(&self.device));
        }
        if lens::is_wanted(settings) && self.shared.lens.is_none() {
            self.shared.lens = Some(lens::Pipelines::new(&self.device));
        }
        let other_lens = ["depthoffield", "motionblur"]
            .iter()
            .any(|name| known.has(name) != settings.has(name));
        let reflects = settings.has("reflections");
        if reflects && self.shared.reflections.is_none() {
            self.shared.reflections = Some(reflections::Pipelines::new(&self.device));
        }
        let ray_reflections = traces && self.shared.world.is_some();
        if ray_reflections && self.shared.reflection_rays.is_none() {
            let graphs = self.scene.graphs.shader_code();
            self.shared.reflection_rays = Some(reflections::Rays::new(&self.device, graphs));
        }
        if self.targets.reflections.is_some() != reflects
            || (self.targets.reflections.as_ref())
                .is_some_and(|known| known.has_rays() != ray_reflections)
            || self.targets.many_lights.is_some() != many_lights
            || self.targets.sun.is_some() != virtual_shadows
            || self.targets.pyramid.is_some() != hides
            || self.targets.air.is_some() != has_air
            || self.targets.probes_made != self.shared.probes_made
            || self.targets.has_lamp_shadows != self.shared.lamp_shadows.is_on()
            || other_lens
            || self.targets.lens.is_some() != lens::is_wanted(settings)
            || known.drawn_at() != settings.drawn_at()
            || known.has("subsurface") != settings.has("subsurface")
            || known.has("upscaling") != settings.has("upscaling")
            || known.dlss != settings.dlss
        {
            let extra = Extra::of(&self.scene.graphs);
            let size = self.output_size;
            self.targets = Targets::new(
                &self.device,
                &self.queue,
                size,
                settings,
                &self.shared,
                extra,
            );
            self.previous = None;
        }
        if by_demand && self.targets.demand.is_none() {
            self.targets.bind_demand(&self.device, &self.shared);
        }
        let targets = &mut self.targets;
        match &self.shared.data.virtual_textures {
            Some(tiles) => tiles.fit(&self.device, &mut targets.wanted, targets.size.into()),
            None => targets.wanted = None,
        }
        self.prepare_apart();
        if self.targets.decals.is_none() && !self.scene.decals.is_empty() {
            let pipeline = self.decal_pipeline.get_or_insert_with(|| {
                let [color, normal, _] = GBUFFER_FORMATS;
                decals::create_pipeline(&self.device, &self.scene.graphs, [color, normal])
            });
            let pipeline = pipeline.clone();
            let decals = Decals::new(&self.device, pipeline, &self.decal_inputs());
            self.targets.decals = Some(decals);
        }
        if !has_weather {
            (self.targets.wetting, self.roofs) = (None, None);
        } else if self.targets.wetting.is_none() {
            let device = &self.device;
            let pipeline = self.weather_pipeline.get_or_insert_with(|| {
                let [color, normal, _] = GBUFFER_FORMATS;
                weather::create_pipeline(device, [color, normal])
            });
            let pipeline = pipeline.clone();
            let wetting = Wetting::new(device, pipeline, &self.weather_inputs());
            self.targets.wetting = Some(wetting);
        }
        if has_weather && self.roofs.is_none() && self.shared.world.is_some() {
            self.roofs = Some(Roofs::new(&self.device));
        }
        if self.targets.subsurface.is_none() && settings.has("subsurface") {
            let device = &self.device;
            let pipeline = self
                .subsurface_pipeline
                .get_or_insert_with(|| subsurface::create_pipeline(device));
            let targets = &self.targets;
            let [color, ..] = &targets.gbuffer;
            let textures = [color, &targets.depth, &targets.matte, &targets.traits];
            let frame_buffer = &self.shared.frame_buffer;
            let subsurface = Subsurface::new(device, pipeline, frame_buffer, textures);
            self.targets.subsurface = Some(subsurface);
        }
        if self.particles.is_none() && !self.scene.emitters.is_empty() {
            self.particles = Some(Particles::new(&self.device, &self.queue));
        }
        if self.targets.water.is_none() && !self.scene.waters.is_empty() {
            let device = &self.device;
            let pipeline = self
                .water_pipeline
                .get_or_insert_with(|| water::create_pipeline(device));
            let water = Water::new(device, pipeline.clone(), &self.water_inputs());
            self.targets.water = Some(water);
        }
        // It may have been away as a `Side` too, when tiles came or went.
        let tiles = self.shared.data.has_tiles();
        if (self.targets.glass.as_ref()).is_some_and(|glass| glass.has_tiles != tiles) {
            self.targets.glass = None;
        }
        if self.targets.glass.is_none() && self.scene.solid_count() < self.scene.objects.len() {
            let (device, graphs) = (&self.device, &self.scene.graphs);
            let pipelines = self.glass_pipelines.get_or_insert_with(|| {
                let tiles = self.shared.data.virtual_textures.is_some();
                glass::create_pipelines(device, graphs, &gbuffer_formats(graphs, tiles))
            });
            let glass = Glass::new(device, pipelines.clone(), &self.glass_inputs());
            self.targets.glass = Some(glass);
        }
    }

    fn water_inputs(&self) -> water::Inputs<'_> {
        let (shared, targets) = (&self.shared, &self.targets);
        water::Inputs {
            data: &shared.data,
            frame_buffer: &shared.frame_buffer,
            views: shared.visibility.views(),
            shadow_map: &shared.shadows.map,
            shadow_sampler: &shared.shadows.sampler,
            linear_sampler: &shared.linear_sampler,
            environment: &shared.panorama.view,
            environment_sampler: &shared.panorama.sampler,
            cloud_noise: &shared.cloud_noise,
            lit: (targets.air.as_ref()).map_or(&targets.hdr, |air| &air.lit),
            depth: &targets.depth,
            motion: &targets.gbuffer[2],
        }
    }

    fn glass_inputs(&self) -> glass::Inputs<'_> {
        let (shared, targets) = (&self.shared, &self.targets);
        glass::Inputs {
            scene: &self.scene,
            data: &shared.data,
            frame_buffer: &shared.frame_buffer,
            views: shared.visibility.views(),
            shadow_map: &shared.shadows.map,
            shadow_sampler: &shared.shadows.sampler,
            linear_sampler: &shared.linear_sampler,
            environment: &shared.panorama.view,
            environment_sampler: &shared.panorama.sampler,
            cloud_noise: &shared.cloud_noise,
            reflection_table: &shared.reflection_table,
            clusters: &shared.clusters,
            probes: (shared.probes.as_ref()).map_or(&shared.no_probes, |probes| &probes.textures),
            fog: (targets.air.as_ref()).map_or(&shared.cloud_noise.texture, |air| air.fog()),
            lit: &targets.hdr,
            depth: &targets.depth,
            motion: &targets.gbuffer[2],
        }
    }

    fn weather_inputs(&self) -> weather::Inputs<'_> {
        let [color, normal, _] = &self.targets.gbuffer;
        weather::Inputs {
            frame_buffer: &self.shared.frame_buffer,
            color,
            normal,
            depth: &self.targets.depth,
            roofs: self.roofs.as_ref(),
        }
    }

    fn decal_inputs(&self) -> decals::Inputs<'_> {
        let [color, normal, _] = &self.targets.gbuffer;
        decals::Inputs {
            data: &self.shared.data,
            frame_buffer: &self.shared.frame_buffer,
            color,
            normal,
            depth: &self.targets.depth,
        }
    }

    /// True if the wind moves something.
    fn is_windy(&self, frame: &Frame) -> bool {
        frame.settings.has("wind") && self.facts.sways
    }

    /// False if the graphics card can't draw virtual shadow maps.
    pub fn can_page_shadows(&self) -> bool {
        VirtualShadows::is_possible(&self.device)
    }

    fn has_virtual_shadows(&self, settings: Settings) -> bool {
        wants_virtual_shadows(settings) && self.can_page_shadows()
    }

    fn shadow_inputs(&self) -> virtual_shadows::Inputs<'_> {
        virtual_shadows::Inputs {
            device: &self.device,
            queue: &self.queue,
            scene: &self.scene,
            data: &self.shared.data,
            visibility: &self.shared.visibility,
            frame_buffer: &self.shared.frame_buffer,
        }
    }

    /// Lights the probes anew before the next picture, for a camera that is somewhere else.
    pub fn restart_light(&mut self) {
        if let Some(probes) = &mut self.shared.probes {
            probes.restart();
        }
    }

    /// Whether Many Lights only looks at some of the lamps for each pixel. The same until the next edit, or
    /// what is known from earlier frames would mean something else.
    fn is_crowded(&mut self, settings: Settings, time: f32) -> bool {
        if self.targets.many_lights.is_none() || !settings.has("clusters") {
            return false;
        }
        let lights = &self.scene.lights;
        *(self.crowded).get_or_insert_with(|| many_lights::is_crowded(lights, time))
    }

    /// False if this computer can't trace rays.
    pub fn can_bounce_light(&self) -> bool {
        World::is_possible(&self.device)
    }

    /// False once virtualized geometry had no room for this scene, so whole meshes are drawn.
    pub fn clusters_fit(&self) -> bool {
        let virtualized = self.shared.virtualized.as_ref();
        virtualized.is_none_or(|virtualized| virtualized.fits())
    }

    pub fn size(&self) -> UVec2 {
        self.targets.size
    }

    /// Where the lit picture is, before it is made ready for the screen.
    pub fn hdr(&self) -> &wgpu::TextureView {
        &self.targets.hdr
    }

    /// The color, normal and motion of what each pixel shows, and its depth.
    pub fn surfaces(&self) -> ([&wgpu::TextureView; 3], &wgpu::TextureView) {
        (self.targets.gbuffer.each_ref(), &self.targets.depth)
    }

    /// The light that surfaces give off. A single pixel if none does.
    pub fn glow(&self) -> &wgpu::TextureView {
        &self.targets.glow
    }

    /// Only finds out what each pixel shows, also of surfaces seen from behind, because rays hit
    /// those too. Call `prepare` first.
    pub fn draw_surfaces(&self, encoder: &mut wgpu::CommandEncoder) {
        self.shared.visibility.cull(encoder, &mut None);
        self.draw_gbuffer(encoder, &mut None, Part::FromBehind);
    }

    pub fn panorama(&self) -> &Panorama {
        &self.shared.panorama
    }

    pub fn data(&self) -> &SceneData {
        &self.shared.data
    }

    pub fn frame_buffer(&self) -> &wgpu::Buffer {
        &self.shared.frame_buffer
    }

    /// Moves the scene to where it is in `frame`, and describes the frame to the shaders.
    pub fn prepare(&mut self, frame: &Frame) -> FrameUniform {
        let (device, queue) = (&self.device, &self.queue);
        (self.shared.data.tracks).follow(device, queue, &self.marks, frame.camera.position);
        // Only `draw` makes a lit picture that the next frame can use.
        let is_crowded = self.is_crowded(frame.settings, frame.time);
        // What Many Lights remembers means something else then.
        let same_way = std::mem::replace(&mut self.was_crowded, is_crowded) == is_crowded;
        let has_history =
            std::mem::take(&mut self.targets.has_history) && self.previous.is_some() && same_way;
        let size = self.targets.size.as_vec2();
        let clean = frame.camera.view_projection(size.x / size.y);
        let jitter = self.jitter() * vec2(2.0, -2.0) / size;
        let view_projection = Mat4::from_translation(jitter.extend(0.0)) * clean;
        let previous = self.previous.unwrap_or(Previous {
            camera: frame.camera,
            view_projection: clean,
            jitter: Vec2::ZERO,
            time: frame.time,
            edits: self.edits,
        });
        let longest = if previous.edits != self.edits {
            3
        } else if self.targets.many_lights.is_some() && self.is_windy(frame) {
            12
        } else if self.targets.many_lights.is_some()
            && !(self.shared.data).is_same_at(&self.scene, previous.time, frame.time)
        {
            // While something moves, old shadows have to go soon.
            12
        } else {
            64
        };
        self.breeze = Breeze {
            wind: (self.scene.sky)(frame.time).weather.wind(),
            eye: frame.camera.position,
        };
        let times = [frame.time, previous.time];
        (self.shared.data).update(&self.queue, &self.scene, times, &self.breeze);
        let environment = self.scene.environment.as_ref();
        self.shared.panorama.show(&self.queue, environment);
        let place = frame.camera.position;
        let (sky, film_tone) = self.scene.sky_around(frame.time, place);
        let lamps: Vec<_> = (self.scene.lights.iter())
            .map(|light| light.at(frame.time))
            .collect();
        let shadowed_lamps = lamp_shadows::choose(&lamps, &frame.camera);
        // Errors smaller than half a pixel of the finished picture can't be seen. When more pixels
        // are drawn than that, those count.
        let slope = frame.camera.slopes(size.x / size.y).y;
        let half_pixel = slope / size.y.max(self.output_size.y as f32);
        // Meshes may be wrong by half a pixel that is drawn, or a texel of a shadow. Upscaling
        // doesn't bring back more of their shape than that.
        let mesh_error = slope / size.y;
        let mut settings = frame.settings;
        if self.targets.sun.is_none() {
            // The shaders then use the other shadow map.
            settings.switch("virtualshadows", false);
        }
        if self.targets.air.is_none() {
            settings.switch("volumetrics", false);
        }
        if self.targets.pyramid.is_none() {
            settings.switch("occlusion", false);
        }
        if self.targets.subsurface.is_none() {
            settings.switch("subsurface", false);
        }
        if self.targets.many_lights.is_some() && self.targets.air.is_none() {
            // Rays find the shadows, and nothing looks into the shadow maps of lamps.
            settings.switch("lampshadows", false);
        }
        self.measures = settings.has("autoexposure");
        let now = std::time::Instant::now();
        // Previews in between don't count.
        let last = match self.takes_time {
            true => self.shown_at.replace(now),
            false => None,
        };
        let seconds = last.map(|last| (now - last).as_secs_f32());
        self.targets.exposure.wait(&self.queue, seconds);
        if let Some(lens) = &self.targets.lens {
            lens.wait(&self.queue, seconds);
        }
        let uniform = FrameUniform {
            view_projection,
            inverse_view_projection: view_projection.inverse(),
            previous_view_projection: previous.view_projection,
            view: frame.camera.view(),
            slopes: frame
                .camera
                .slopes(size.x / size.y)
                .extend(NEAR)
                .extend(half_pixel),
            jitter: (jitter.extend(frame.time)).extend(f32::from(self.hides_sky)),
            camera_position: frame.camera.position.extend(1.0),
            sun_direction: sky.sun_direction.extend(SUN_RADIUS),
            sun_color: sky.sun_color.extend(sky.haze),
            zenith: sky.zenith.extend(sky.exposure),
            horizon: sky.horizon.extend(sky.fog),
            sky_irradiance: self.irradiance(&sky),
            map: sky.map.map_or(Vec4::ZERO, |map| {
                Vec4::new(1.0, map.turn, map.strength, f32::from(map.background))
            }),
            size: Vec4::new(size.x, size.y, 1.0 / size.x, 1.0 / size.y),
            probe_levels: match self.shared.probes {
                Some(_) => probes::levels(frame.camera.position),
                None => Default::default(),
            },
            probe_turn: [0; 4],
            light_count: self.scene.lights.len() as u32,
            settings: settings.bits(),
            number: self.number,
            sample: 0,
            shadowed_lamps,
            has_history: u32::from(has_history),
            longest,
            previous_jitter: (previous.jitter.extend(frame.camera.rise()))
                .extend(f32::from(u8::from(frame.camera.is_panorama()))),
            air: Vec4::new(
                match sky.weather.fog_height {
                    height if height > 0.0 => 1.0 / height,
                    _ => 0.0,
                },
                sky.weather.clouds,
                sky.weather.cloud_height,
                // Each of them would be blurred as much as the ones between them together.
                self.shown_for_each(frame.settings) as f32,
            ),
            wind: (sky.weather.wind().extend(previous.time)).extend(self.detail_of_images()),
            look: self.look(&sky, film_tone, frame),
            weather: {
                let cover = weather::cover(&self.scene, frame.time);
                let has_roofs = f32::from(u8::from(self.roofs.is_some()));
                Vec4::new(cover.wet, cover.snow, cover.drops, has_roofs)
            },
            savings: Vec4::ZERO,
            lens: {
                let slope = frame.camera.slopes(1.0).y;
                let blur = frame.camera.aperture / (4.0 * slope);
                // Fog, water, glass and particles look into the usual shadow map.
                let is_read = self.targets.sun.is_none()
                    || self.targets.air.is_some()
                    || !self.scene.waters.is_empty()
                    || self.targets.glass.is_some()
                    || !self.scene.emitters.is_empty();
                // At night there is nothing to block.
                let is_lit = settings.has("sun") && sky.sun_color.max_element() > 0.0;
                let has_maps = f32::from(u8::from(is_read && is_lit));
                Vec4::new(
                    blur,
                    frame.camera.focus,
                    has_maps,
                    f32::from(u8::from(is_crowded)),
                )
            },
        };
        self.glows = uniform.look[0].x > 0.0;
        self.write_frame(&uniform);
        let mut views = [(view_projection, [[mesh_error, 0.0]; 2]); visibility::VIEWS];
        views[visibility::CAMERA].1[0][0] = mesh_error * self.savings.ground_error;
        views[visibility::LATE].1 = views[visibility::CAMERA].1;
        let cascades = shadows::cascades(&frame.camera, size.x / size.y, sky.sun_direction);
        let shadows = self.plan_shadows(frame, cascades);
        // The soft edge of a shadow hides an error of two texels, and for plants four look the same. With
        // a virtual shadow map, only fog, water and particles look into this one.
        let coarser = if self.targets.sun.is_some() {
            [12.0; 2]
        } else {
            [2.0, self.savings.shadow_error]
        };
        for (view, part) in views[1..].iter_mut().zip(shadows.views) {
            *view = (part.view, coarser.map(|texels| [0.0, part.texel * texels]));
        }
        let sides = views[visibility::FIRST_LAMP_VIEW..].chunks_mut(FACES);
        self.lamp_sides = 0;
        for (place, (sides, lamp)) in sides.zip(shadowed_lamps).enumerate() {
            if let Some(lamp) = lamps.get(lamp as usize) {
                self.lamp_sides |= lamp_shadows::lit_sides(lamp) << (place * FACES);
                for (view, from_lamp) in sides.iter_mut().zip(lamp_shadows::views(lamp)) {
                    // As detailed as the camera sees it, so that shadows fit what casts them.
                    *view = (from_lamp, [[mesh_error, 0.0]; 2]);
                }
            }
        }
        let kept = shadows.moved.map(shadows::kept);
        let (has_maps, lamp_sides) = (uniform.lens.z > 0.0, self.lamp_sides);
        let given = visibility::Foresight {
            scene: &self.scene,
            data: &self.shared.data,
            time: frame.time,
            camera: frame.camera.position,
            culls: settings.has("culling"),
            simplifies: settings.has("lod"),
            is_drawn: &|view| match view {
                visibility::CAMERA | visibility::LATE => true,
                view if view < visibility::FIRST_LAMP_VIEW => has_maps && settings.has("shadows"),
                view => {
                    let side = view - visibility::FIRST_LAMP_VIEW;
                    settings.has("lampshadows") && lamp_sides >> side & 1 == 1
                }
            },
        };
        self.shared
            .visibility
            .update(&self.queue, views, kept, &given);
        self.detail = mesh_error;
        self.moved = Some(Moved {
            camera: frame.camera,
            aspect: size.x / size.y,
            before: previous.view_projection,
            reset: self.previous.is_none(),
            still: self.previous.is_some_and(|last| {
                last.camera == frame.camera && last.time == frame.time && last.edits == self.edits
            }),
        });
        self.previous = Some(Previous {
            camera: frame.camera,
            view_projection: clean,
            jitter,
            time: frame.time,
            edits: self.edits,
        });
        self.number = self.number.wrapping_add(1);
        uniform
    }

    /// Chooses the parts of the sun's shadow map that this frame draws. `new` is where each would be.
    fn plan_shadows(&mut self, frame: &Frame, new: [Cascade; shadows::CASCADES]) -> FarShadows {
        let mut plan = FarShadows {
            views: new,
            drawn: [true; shadows::CASCADES],
            fresh: [true; shadows::CASCADES],
            moved: [None; shadows::CASCADES],
            camera: frame.camera,
            time: frame.time,
            settings: frame.settings,
            savings: self.savings,
            edits: self.edits,
        };
        // Whatever draws the map says so afterwards.
        if let Some(known) = self.known_shadows.take() {
            let step = frame.time - known.time;
            let goes_on = known.edits == self.edits && (0.0..0.1).contains(&step);
            // Once everything stands still, all parts have to show the same moment.
            let stands_still = step == 0.0 && known.camera == frame.camera;
            let only_far = self.targets.sun.is_some();
            if only_far
                && goes_on
                && !stands_still
                && known.camera.position.distance(frame.camera.position) < 2.0
            {
                // Only fog, water and particles look into this map, and they are too blurry to show
                // that it is a few frames old. So one part is drawn in each frame.
                let last = known.drawn.iter().rposition(|drawn| *drawn).unwrap_or(0);
                let next = (last + 1) % shadows::CASCADES;
                for part in (0..shadows::CASCADES).filter(|part| *part != next) {
                    plan.views[part] = known.views[part];
                    plan.drawn[part] = false;
                }
            } else if !only_far
                && goes_on
                && !stands_still
                && shadows::is_near(&known.camera, &frame.camera)
            {
                // The one that the last frame drew.
                let kept = shadows::NEAR_PARTS + usize::from(!known.drawn[shadows::NEAR_PARTS]);
                plan.views[kept] = known.views[kept];
                plan.drawn[kept] = false;
            }
            let is_still = known.edits == self.edits
                && known.settings == frame.settings
                && known.savings == self.savings
                && (self.shared.data).is_same_at(&self.scene, known.time, frame.time)
                && (known.time == frame.time || !self.is_windy(frame));
            for (part, view) in known.views.iter().enumerate() {
                let stays = is_still && known.fresh[part];
                // The sun would see exactly the same again.
                plan.drawn[part] &= !(stays && *view == new[part]);
                plan.fresh[part] = plan.drawn[part] || stays;
                if plan.drawn[part] && stays && self.savings.shadows {
                    plan.moved[part] = new[part].moved_from(view);
                }
            }
        }
        self.planned_shadows = Some(plan);
        plan
    }

    /// How far to the side the next frame is drawn, in pixels to the right and down.
    fn jitter(&self) -> Vec2 {
        match self.targets.upscaler {
            Some(_) => upscaler::jitter(self.number, self.targets.size, self.output_size),
            None => Vec2::ZERO,
        }
    }

    /// See `Frame::look` in common.wgsl.
    fn look(&self, sky: &Sky, film_tone: f32, frame: &Frame) -> [Vec4; 3] {
        let (look, film_tone) = if frame.settings.has("film") {
            (sky.look, film_tone)
        } else {
            (Look::default(), 0.0)
        };
        [
            Vec4::new(look.bloom, look.contrast, look.saturation, look.vignette),
            look.balance().extend(look.grain),
            Vec4::new(film_tone, self.white(), 0.0, 0.0),
        ]
    }

    /// What every shader reads about the frame. It counts for all commands of the next submission, so
    /// a picture of several submissions can change it in between.
    pub fn write_frame(&self, uniform: &FrameUniform) {
        self.queue
            .write_buffer(&self.shared.frame_buffer, 0, bytemuck::bytes_of(uniform));
    }

    /// See `Frame::sky_irradiance` in common.wgsl.
    fn irradiance(&mut self, sky: &Sky) -> [Vec4; 9] {
        let mut light = [Vec4::ZERO; 9];
        match &self.scene.environment {
            Some(environment) if sky.map.is_some() => {
                light = environment.irradiance.map(|light| light.extend(0.0));
            }
            _ => {
                for (slot, color) in light.iter_mut().zip(self.sky_irradiance(sky)) {
                    *slot = color.extend(0.0);
                }
            }
        }
        light
    }

    fn sky_irradiance(&mut self, sky: &Sky) -> [Vec3; 3] {
        let colors = [sky.zenith, sky.horizon];
        match self.sky_irradiance {
            Some((known, irradiance)) if known == colors => irradiance,
            _ => {
                let irradiance = sky.irradiance();
                self.sky_irradiance = Some((colors, irradiance));
                irradiance
            }
        }
    }

    /// Upscales with a shader of our own from now on.
    pub fn leave_metal_fx(&mut self) {
        self.shared.metal_fx_failed = true;
        self.resize(self.output_size);
    }

    /// The same frame with only those techniques that can change it. One that had something to do stays
    /// until the scene is edited: starting anew each time fog comes and goes would be seen.
    fn without_idle(&mut self, frame: &Frame) -> Frame {
        let (sky, _) = (self.scene).sky_around(frame.time, frame.camera.position);
        let mut settings = frame.settings;
        if !self.can_bounce_light() {
            // Then shadow maps are used instead.
            settings.switch("manylights", false);
        }
        let idle = self.facts.idle(&sky, settings, frame.camera.aperture);
        let is_idle = |name: &str| idle.iter().any(|(idle, _)| *idle == name);
        for (name, _) in TECHNIQUES {
            let bit = Settings::bit(name).expect("a known technique");
            if !is_idle(name) {
                // Each camera has its own lens, and previews of others are drawn in between.
                if *name != "depthoffield" && !self.is_trying {
                    self.needed |= bit;
                }
            } else if self.needed & bit == 0 {
                settings.switch(name, false);
            }
        }
        // Not what the camera of a preview sees.
        if self.takes_time {
            self.idle = idle;
        }
        Frame { settings, ..*frame }
    }

    /// Draws one frame to `output`.
    pub fn draw(
        &mut self,
        output: &wgpu::TextureView,
        frame: &Frame,
        profiler: Option<&mut Profiler>,
    ) {
        if let Some((Upscales::MetalFx(upscaler), _)) = &self.targets.upscaler
            && upscaler.has_failed()
        {
            log::error!("the graphics card gave up on a frame, so MetalFX is not used any more");
            self.leave_metal_fx();
        }
        let frame = &self.without_idle(frame);
        self.fit(frame.settings);
        if self.targets.reflections.is_some() && !self.targets.has_history {
            // Mirrors show the frame before, so the first picture needs one too.
            self.draw_once(output, frame, None);
        }
        self.draw_once(output, frame, profiler);
    }

    /// What rays can hit, if anything needs that.
    pub fn ray_world(&self) -> Option<&wgpu::Tlas> {
        self.shared.world.as_ref().map(|world| &world.tlas)
    }

    /// Whether upscaling may use MetalFX, to compare it with the other way.
    pub fn allow_metal_fx(&mut self, allowed: bool) {
        if self.shared.metal_fx_failed == allowed {
            self.shared.metal_fx_failed = !allowed;
            self.resize(self.output_size);
        }
    }

    /// Why the last frame was not drawn with these settings, although it could look like it.
    pub fn why_invalid(&self, settings: Settings) -> Vec<String> {
        let (shared, targets) = (&self.shared, &self.targets);
        let drawn = (self.output_size * settings.drawn_at() / 100).max(UVec2::ONE);
        let flat = shared.impostors.is_some() && self.flat;
        let upscales = targets.upscaler.is_some();
        let wrong = [
            ("virtualizedgeometry", self.clustered),
            ("streaming", shared.data.keeping() == Keeping::Near),
            ("impostors", flat),
            ("upscaling", upscales),
            (
                "occlusion",
                targets.pyramid.is_some() && shared.occlusion.is_some(),
            ),
            ("virtualtexturing", shared.data.has_tiles()),
            ("virtualshadows", shared.virtual_shadows.is_some()),
            ("gi", shared.probes.is_some() && shared.world.is_some()),
        ];
        let wrong = wrong.iter().filter(|(name, is_on)| {
            let can_stay = ["virtualshadows", "gi", "virtualtexturing"].contains(name);
            settings.has(name) != *is_on && !(can_stay && *is_on)
        });
        let wrong =
            wrong.map(|(name, is_on)| format!("{name} is {}", if *is_on { "on" } else { "off" }));
        let size = (targets.size != drawn).then(|| format!("drawn at {}", targets.size));
        wrong.chain(size).collect()
    }

    /// The same for a picture that is only drawn once. What gets smoother over many frames is given
    /// enough of them.
    pub fn draw_settled(&mut self, output: &wgpu::TextureView, frame: &Frame) {
        // This picture has to have everything.
        let later = std::mem::replace(&mut self.builds_in_background, false);
        let turns = std::mem::replace(&mut self.bends_in_turns, false);
        let frame = &self.without_idle(frame);
        self.fit(frame.settings);
        if self.targets.many_lights.is_some() {
            self.targets.has_history = false;
            for _ in 1..many_lights::SETTLES_AFTER {
                self.draw(output, frame, None);
                // Without this, a large picture could ask for too much at once.
                let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            }
        } else if self.targets.sun.is_some() {
            // The first tells which parts of the shadow it needs.
            self.draw(output, frame, None);
        }
        for round in 0..virtual_shadows::SETTLES_AFTER {
            let shadows = self.shared.virtual_shadows.as_ref();
            // At first, it only knows about the picture before.
            let is_complete = round > 0 && shadows.is_none_or(|shadows| shadows.is_complete());
            if self.targets.sun.is_none() || is_complete {
                break;
            }
            self.draw(output, frame, None);
        }
        // Every part of the shadow should show this moment.
        self.known_shadows = None;
        self.draw(output, frame, None);
        self.builds_in_background = later;
        self.bends_in_turns = turns;
    }

    fn draw_once(
        &mut self,
        output: &wgpu::TextureView,
        frame: &Frame,
        mut profiler: Option<&mut Profiler>,
    ) {
        let uses_tiles = frame.settings.has("virtualtexturing");
        self.update_tiles(false);
        if let Some(last) = self.previous {
            let step = last.camera.position.distance(frame.camera.position);
            if is_cut(&last.camera, &frame.camera, self.step) {
                self.previous = None;
            }
            self.step = step;
        }
        let (jitter, reset) = (self.jitter(), self.previous.is_none());
        let still = (self.previous)
            .is_some_and(|last| (self.shared.data).is_same_at(&self.scene, last.time, frame.time));
        let uniform = self.prepare(frame);
        self.stream_meshes(frame);
        if uses_tiles && reset && !self.loads_in_background {
            self.wait_for_tiles(uniform);
        }
        let many_lights = self.targets.many_lights.is_some();
        let bounce = frame.settings.has("gi");
        if bounce {
            self.start_probes(uniform, frame, still);
        } else if let Some(probes) = &mut self.shared.probes {
            probes.pause();
        }
        // The probes needed them in their places already.
        let is_placed = bounce && self.shared.probes.is_some();
        let traces = (self.targets.reflections.as_ref()).is_some_and(Reflections::has_rays);
        if (many_lights || traces || self.scene.particles_hit() || self.scene.graphs.weather)
            && !is_placed
            && let Some(world) = &mut self.shared.world
        {
            let turns = self.bends_in_turns.then_some(frame.camera.position);
            let mut encoder = self.device.create_command_encoder(&Default::default());
            world.follow(
                &mut encoder,
                &self.scene,
                &self.shared.data,
                frame.camera.position,
                frame.time,
                turns,
            );
            self.queue.submit([encoder.finish()]);
        }
        let encoder = &mut self.device.create_command_encoder(&Default::default());
        let mut commands = Vec::new();
        if let Some(profiler) = &mut profiler {
            profiler.start_frame();
        }
        if self.targets.sun.is_some()
            && let Some(mut shadows) = self.shared.virtual_shadows.take()
        {
            let sun = uniform.sun_direction.truncate();
            let now = virtual_shadows::Now {
                camera: frame.camera.position,
                sun,
                time: frame.time,
                is_windy: frame.settings.has("wind"),
            };
            let all = !self.builds_in_background;
            shadows.draw_pages(&self.shadow_inputs(), now, all, &mut profiler);
            self.shared.virtual_shadows = Some(shadows);
        }
        let virtualizes = frame.settings.has("virtualizedgeometry");
        self.clustered = virtualizes && self.prepare_clusters();
        let exact = if frame.settings.has("lod") {
            self.detail
        } else {
            0.0
        };
        let clusters = self.shared.virtualized.as_ref().filter(|_| self.clustered);
        let wrong = clusters.map_or(0.0, |clusters| clusters.error_of_whole(exact));
        let place = std::mem::offset_of!(FrameUniform, savings);
        (self.queue).write_buffer(
            &self.shared.frame_buffer,
            place as u64,
            bytemuck::bytes_of(&wrong),
        );
        let virtualized = self.shared.virtualized.as_ref();
        self.makes_clusters = virtualizes && virtualized.is_some_and(|all| all.is_making());
        self.flat = frame.settings.has("impostors");
        if self.flat {
            self.take_pictures();
        }
        self.voxelized = frame.settings.has("voxeltrees");
        if self.voxelized {
            self.prepare_voxels();
        }
        let shared = &mut self.shared;
        shared.visibility.cull(encoder, &mut profiler);
        if let Some(voxels) = shared.voxels.as_ref().filter(|_| self.voxelized) {
            voxels.choose(&self.device, &self.queue, encoder, &mut profiler);
        }
        // With occlusion culling, they wait until it is known what hides them.
        let (device, queue) = (&self.device, &self.queue);
        let hides = self.targets.pyramid.is_some() && shared.occlusion.is_some();
        let impostors = shared.impostors.as_ref().filter(|_| self.flat && !hides);
        if let Some(impostors) = impostors {
            impostors.choose(device, queue, encoder, None, &mut profiler);
        }
        let lod = frame.settings.has("lod");
        let choice = virtualized_geometry::Choice {
            object_count: shared.data.object_count,
            view_projection: uniform.view_projection,
            culling: frame.settings.has("culling"),
            error_per_meter: if lod { self.detail } else { 0.0 },
            show_clusters: frame.settings.has("showclusters"),
        };
        if let Some(virtualized) = shared.virtualized.as_ref().filter(|_| self.clustered) {
            let pyramid = self.targets.pyramid.as_ref().filter(|_| hides);
            let hidden = pyramid.map(|pyramid| virtualized_geometry::Hidden {
                seen: shared.visibility.seen(),
                pyramid: &pyramid.all,
                late: false,
            });
            virtualized.cull(device, queue, encoder, &mut profiler, &choice, hidden);
        }
        if frame.settings.has("shadows") && uniform.lens.z > 0.0 {
            let plan = self.planned_shadows;
            let drawn = plan.map_or([true; _], |plan| plan.drawn);
            let moved = plan.map_or([None; _], |plan| plan.moved);
            let voxels = shared.voxels.as_ref().filter(|_| self.voxelized);
            let inputs = (&shared.data, &shared.visibility, voxels);
            let gpu = (&self.device, &self.queue);
            (shared.shadows).draw(gpu, encoder, inputs, drawn, moved, &mut profiler);
            self.known_shadows = self.planned_shadows;
        }
        // Fog doesn't know what rays found.
        let wants_maps = !many_lights || self.targets.air.is_some();
        let shadow_maps = frame.settings.has("lampshadows") && wants_maps;
        if shadow_maps && frame.settings.has("lights") {
            let sides = self.lamp_sides;
            let (data, visibility) = (&shared.data, &shared.visibility);
            let caster = &shared.shadows.caster;
            (shared.lamp_shadows).draw(encoder, caster, data, visibility, sides, &mut profiler);
        }
        if bounce && let Some(probes) = &shared.probes {
            probes.update(encoder, &mut profiler);
        }
        self.draw_gbuffer(encoder, &mut profiler, Part::Seen);
        let shared = &self.shared;
        if let Some((pyramid, pipelines)) =
            (self.targets.pyramid.as_ref()).zip(shared.occlusion.as_ref())
        {
            pyramid.update(encoder, pipelines, &mut profiler);
            shared.visibility.cull_late(
                &self.device,
                encoder,
                &shared.frame_buffer,
                &shared.data,
                &pyramid.all,
                &mut profiler,
            );
            let (device, queue) = (&self.device, &self.queue);
            if let Some(virtualized) = shared.virtualized.as_ref().filter(|_| self.clustered) {
                let hidden = Some(virtualized_geometry::Hidden {
                    seen: shared.visibility.seen(),
                    pyramid: &pyramid.all,
                    late: true,
                });
                virtualized.cull(device, queue, encoder, &mut profiler, &choice, hidden);
            }
            if let Some(impostors) = shared.impostors.as_ref().filter(|_| self.flat) {
                impostors.choose(device, queue, encoder, Some(&pyramid.all), &mut profiler);
            }
            self.draw_gbuffer(encoder, &mut profiler, Part::Late);
        }
        self.finish_gbuffer(encoder, &mut profiler);
        if uses_tiles {
            gather_tiles(&mut self.shared.data, &self.targets, encoder, &mut profiler);
        }
        if let Some(decals) = &self.targets.decals {
            decals.draw(encoder, &self.decal_inputs(), &mut profiler);
        }
        if uniform.weather.x > 0.0 || uniform.weather.y > 0.0 {
            if let Some((roofs, world)) = self.roofs.as_mut().zip(self.shared.world.as_ref()) {
                let card = (&self.device, &self.queue);
                let (camera, version) = (frame.camera.position, self.edits);
                roofs.find(card, encoder, world, camera, version, &mut profiler);
            }
            if let Some(wetting) = &self.targets.wetting {
                let inputs = self.weather_inputs();
                wetting.draw(&self.device, encoder, &inputs, &mut profiler);
            }
        }
        if let Some((shadows, target)) =
            (self.shared.virtual_shadows.as_mut()).zip(self.targets.sun.as_ref())
        {
            shadows.light(encoder, target, &mut profiler);
        }
        let shared = &self.shared;
        if frame.settings.has("clusters") {
            // The shader has groups of 64 blocks in a row, instead of 8 x 8 pixels.
            gfx::compute(
                encoder,
                &mut profiler,
                "clusters",
                &shared.cluster_pipeline,
                &shared.cluster_bindings,
                (CLUSTERS / 8, 1),
            );
        }
        if let Some((lights, pipelines)) =
            (self.targets.many_lights.as_mut()).zip(shared.many_lights.as_ref())
        {
            lights.draw(encoder, pipelines, uniform.lens.w > 0.0, &mut profiler);
        }
        if frame.settings.has("gtao") {
            let targets = &self.targets;
            let half = targets.size.map(|side| side.div_ceil(2));
            for (name, pipeline, bindings, size) in [
                ("gtao", &shared.gtao_pipeline, &targets.gtao, half),
                (
                    "gtao blur",
                    &shared.blur_pipeline,
                    &targets.blur,
                    targets.size,
                ),
            ] {
                let size = size.into();
                gfx::compute(encoder, &mut profiler, name, pipeline, bindings, size);
            }
        }
        if let Some((demand, pipeline)) = (self.targets.demand.as_ref())
            .zip(shared.demand_pipeline.as_ref())
            .filter(|_| bounce && frame.settings.has("demandprobes"))
        {
            // One pixel of every 8 x 8.
            let size = self.targets.size.map(|side| side.div_ceil(8)).into();
            gfx::compute(
                encoder,
                &mut profiler,
                "probe demand",
                pipeline,
                demand,
                size,
            );
        }
        let mirrors = self
            .targets
            .reflections
            .as_ref()
            .zip(shared.reflections.as_ref());
        if let Some((reflections, pipelines)) = mirrors {
            reflections.follow_rays(encoder, pipelines, &mut profiler);
            if let Some((rays, world)) = shared.reflection_rays.as_ref().zip(shared.world.as_ref())
            {
                let inputs = reflections::Traced {
                    data: &shared.data,
                    world,
                    frame_buffer: &shared.frame_buffer,
                    depth: &self.targets.depth,
                    normal: &self.targets.gbuffer[1],
                    probes: (shared.probes.as_ref())
                        .map_or(&shared.no_probes, |probes| &probes.textures),
                    sampler: &shared.linear_sampler,
                    panorama: &shared.panorama,
                };
                reflections.trace(&self.device, encoder, rays, &inputs, &mut profiler);
            }
        }
        gfx::compute(
            encoder,
            &mut profiler,
            "lighting",
            &shared.lighting_pipeline,
            &self.targets.lighting,
            self.targets.size.into(),
        );
        // Without any material that light gets into, it would go through all pixels for nothing.
        let gets_in = !self.scene.changing_materials.is_empty()
            || (self.scene.materials.iter()).any(|material| material.scatter > 0.0);
        if let Some(subsurface) = self.targets.subsurface.as_ref().filter(|_| gets_in) {
            let lit = (self.targets.air.as_ref()).map_or(&self.targets.hdr, |air| &air.lit);
            subsurface.draw(encoder, lit, &mut profiler);
        }
        let glass = self.targets.glass.as_ref();
        let from = glass::View {
            position: frame.camera.position,
            view: uniform.view,
            slopes: frame.camera.reach(uniform.size.x / uniform.size.y).into(),
            time: frame.time,
        };
        if let (Some(glass), Some(_)) = (glass, &self.targets.water) {
            // Before there is fog.
            let inputs = glass::Inputs {
                lit: self.water_inputs().lit,
                ..self.glass_inputs()
            };
            let place = glass::Place::BehindWater;
            glass.draw(encoder, &inputs, &from, place, &mut profiler);
        }
        if let Some(water) = &self.targets.water {
            let size = uniform.size;
            let view = water::View {
                planes: visibility::planes(uniform.view_projection),
                position: frame.camera.position,
                pixel: 2.0 * frame.camera.reach(size.x / size.y)[1] / size.y,
            };
            // As `wave_strength` in water.wgsl.
            let wind = uniform.wind.truncate().truncate().length() / 3.0;
            let waters = (self.scene.waters.iter())
                .map(|water| (water.transform_at(frame.time), water.sway * wind.powf(0.8)));
            water.draw(encoder, &self.water_inputs(), &view, waters, &mut profiler);
        }
        if let Some((air, pipelines)) = self.targets.air.as_ref().zip(shared.air.as_ref()) {
            let inputs = air::Inputs {
                frame_buffer: &shared.frame_buffer,
                views: shared.visibility.views(),
                shadow_map: &shared.shadows.map,
                shadow_sampler: &shared.shadows.sampler,
                lights: &shared.data.lights,
                clusters: &shared.clusters,
                lamp_shadow_map: &shared.lamp_shadows.map,
                linear_sampler: &shared.linear_sampler,
                environment: &shared.panorama.view,
                environment_sampler: &shared.panorama.sampler,
                noise: &shared.cloud_noise,
                depth: &self.targets.depth,
                hdr: &self.targets.hdr,
            };
            let has_clouds = uniform.air.y > 0.0;
            let device = &self.device;
            air.draw(
                device,
                encoder,
                pipelines,
                &inputs,
                has_clouds,
                &mut profiler,
            );
        }
        if let Some((reflections, pipelines)) = mirrors {
            reflections.remember(encoder, pipelines, &mut profiler);
        }
        // After the fog, because that only knows how far away what is behind them is.
        if let Some(particles) = &mut self.particles {
            let air = self.targets.air.as_ref();
            let inputs = particles::Inputs {
                data: &shared.data,
                world: shared.world.as_ref(),
                frame_buffer: &shared.frame_buffer,
                views: shared.visibility.views(),
                shadow_map: &shared.shadows.map,
                shadow_sampler: &shared.shadows.sampler,
                linear_sampler: &shared.linear_sampler,
                environment: &shared.panorama.view,
                environment_sampler: &shared.panorama.sampler,
                depth: &self.targets.depth,
                cloud_noise: &shared.cloud_noise,
                fog: air.map_or(&shared.cloud_noise.texture, |air| air.fog()),
                hdr: &self.targets.hdr,
            };
            particles.draw(
                &self.device,
                &self.queue,
                encoder,
                &inputs,
                &self.scene,
                particles::Moment {
                    time: frame.time,
                    wind: Vec2::new(uniform.wind.x, uniform.wind.y),
                    camera: frame.camera.position,
                    toward: frame.camera.forward(),
                },
                &mut profiler,
            );
        }
        // After everything that can be seen through it.
        if let Some(glass) = glass {
            let place = glass::Place::BeforeWater;
            glass.draw(encoder, &self.glass_inputs(), &from, place, &mut profiler);
        }
        if let Some((Upscales::Own(upscaler), output)) = &self.targets.upscaler {
            upscaler.draw(&self.queue, encoder, output, reset, &mut profiler);
        }
        if let Some((Upscales::MetalFx(upscaler), output)) = &self.targets.upscaler {
            // Its commands don't go through `wgpu`, so they need an encoder of their own.
            let next = self.device.create_command_encoder(&Default::default());
            commands.push(std::mem::replace(encoder, next).finish());
            let input = upscaler::Input {
                color: &self.targets.hdr,
                depth: &self.targets.depth,
                motion: &self.targets.gbuffer[2],
                output,
                size: self.targets.size,
                jitter,
                reset,
            };
            commands.push(upscaler.encode(&self.device, &input));
        }
        if matches!(&self.targets.upscaler, Some((Upscales::Dlss(_), _)))
            || self.shown_for_each(frame.settings) > 1
        {
            self.add_sky_motion(encoder, &mut profiler);
        }
        if let Some((Upscales::Dlss(scaler), output)) = &mut self.targets.upscaler {
            let input = upscaler::Input {
                color: &self.targets.hdr,
                depth: &self.targets.depth,
                motion: &self.targets.gbuffer[2],
                output,
                size: self.targets.size,
                jitter,
                reset,
            };
            // As with MetalFX.
            let upscaling = scaler.encode(encoder, &input);
            if upscaling.is_none() {
                // From the next picture on, the upscaler of Maximus does it.
                self.shared.dlss = None;
                self.targets.settings.dlss = dlss::Use::Off;
            }
            let next = self.device.create_command_encoder(&Default::default());
            commands.push(std::mem::replace(encoder, next).finish());
            commands.extend(upscaling);
        }
        if let Some(lens) = &self.targets.lens {
            lens.draw(encoder, &mut profiler);
        }
        self.tonemap(encoder, output, &mut profiler);
        if frame.grid {
            self.draw_grid(encoder, output, &self.shared.grid_pipeline);
            if let Some(brighter) = self.brighter_than(output) {
                self.draw_grid(encoder, &brighter.picture, &brighter.grid);
            }
        }
        if let Some(profiler) = profiler {
            profiler.end_frame(encoder);
        }
        let next = self.device.create_command_encoder(&Default::default());
        commands.push(std::mem::replace(encoder, next).finish());
        self.queue.submit(commands);
        self.targets.has_history = self.targets.reflections.is_some() || many_lights;
        if let Some(tiles) = &self.shared.data.virtual_textures {
            tiles.submitted();
        }
        if let Some(virtualized) = &mut self.shared.virtualized
            && self.clustered
        {
            virtualized.check_room();
        }
    }

    /// See sky_motion.wgsl.
    fn add_sky_motion(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let pipeline = self.shared.sky_motion.get_or_init(|| {
            let source = include_str!("shaders/sky_motion.wgsl");
            let module = gfx::shader(&self.device, "sky motion", source);
            let depth = wgpu::DepthStencilState {
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Equal),
                ..gfx::closest_wins(DEPTH_FORMAT)
            };
            let targets = [Some(MOTION_FORMAT.into())];
            let (label, primitive) = ("sky motion", Default::default());
            gfx::render_pipeline(
                &self.device,
                label,
                &module,
                primitive,
                Some(depth),
                &targets,
            )
        });
        let bindings = gfx::bind(
            &self.device,
            &pipeline.get_bind_group_layout(0),
            &[(0, self.shared.frame_buffer.as_entire_binding())],
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sky motion"),
            color_attachments: &[gfx::draw_on(&self.targets.gbuffer[2])],
            depth_stencil_attachment: gfx::draw_on_depth(&self.targets.depth),
            timestamp_writes: profiler
                .as_mut()
                .map(|profiler| profiler.render("sky motion")),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The size of a pixel for reading the images of materials, in pixels. DLSS makes a picture as sharp
    /// as a large one only from images that are as fine as there, and half a pixel more, because it sees
    /// each place many times.
    fn detail_of_images(&self) -> f32 {
        #[cfg(test)]
        if let Some(pixel) = self.image_pixel {
            return pixel;
        }
        match &self.targets.upscaler {
            Some((Upscales::Dlss(_), _)) => {
                self.targets.size.x as f32 / self.output_size.x as f32 * 0.5
            }
            _ => 1.0,
        }
    }

    /// How many pictures can be shown for each one that is drawn. 1 if none can be made up.
    pub fn most_frames(&self) -> u32 {
        if self.cant_make_up {
            return 1;
        }
        (self.shared.dlss.as_ref()).map_or(1, Dlss::most_frames)
    }

    /// The size of the finished picture.
    pub fn output_size(&self) -> UVec2 {
        self.output_size
    }

    /// How many pictures these settings show for each one that is drawn.
    pub fn shown_for_each(&self, settings: Settings) -> u32 {
        settings.frames.min(self.most_frames())
    }

    pub fn has_dlss(&self) -> bool {
        self.shared.dlss.is_some()
    }

    /// Whether the last drawn picture shows the same as the one before, so that nothing is in between.
    pub fn stands_still(&mut self) -> bool {
        let still = self.moved.as_ref().is_some_and(|moved| moved.still);
        if still && self.made_up_at == Some(self.number.wrapping_sub(1)) {
            // What is made up next can still start from the picture that it knows.
            self.made_up_at = Some(self.number);
        }
        still
    }

    /// The picture that was made up last.
    pub fn made_up(&self) -> Option<&wgpu::TextureView> {
        let (_, generator) = self.generator.as_ref()?;
        Some(generator.as_ref()?.picture())
    }

    /// Makes up a picture between the last drawn one and `shown`, which was drawn just now: number
    /// `index` of `count`, from 1. They have to be made in order. `None` if that doesn't work.
    /// The colors are those of the screen, and it is only there until the next.
    pub fn make_up(
        &mut self,
        shown: &wgpu::TextureView,
        index: u32,
        count: u32,
    ) -> Option<&wgpu::TextureView> {
        let sizes = [self.output_size, self.targets.size];
        let known = self.generator.as_ref().map(|(known, _)| *known);
        if known != Some(sizes) {
            let dlss = self.shared.dlss.as_ref()?;
            self.generator = Some((sizes, dlss.generator(&self.queue, sizes)));
            self.made_up_at = None;
        }
        let mut moved = self.moved.clone()?;
        let (_, generator) = self.generator.as_mut()?;
        let Some(generator) = generator else {
            self.cant_make_up = true;
            return None;
        };
        if index == 1 {
            let last = self.made_up_at.replace(self.number);
            self.follows = last.is_some_and(|last| last.wrapping_add(1) == self.number);
        }
        // It doesn't know the picture before.
        moved.reset |= !self.follows;
        let between = Between {
            shown,
            depth: &self.targets.depth,
            motion: &self.targets.gbuffer[2],
            moved: &moved,
        };
        self.cant_make_up = !generator.draw(&self.queue, &between, index, count);
        (!self.cant_make_up).then(|| generator.picture())
    }

    /// See `VirtualTextures::update`.
    fn update_tiles(&mut self, waits: bool) -> u32 {
        let (device, shared) = (&self.device, &mut self.shared);
        let Some(tiles) = shared.data.virtual_textures.as_mut() else {
            return 0;
        };
        let complete = tiles.update(device, &self.queue, waits);
        let (grown, moved) = (tiles.take_grown(), tiles.take_moved());
        if grown {
            self.bind_images();
        } else if moved
            && shared.data.batches.iter().any(|batch| batch.cutout)
            && let Some(shadows) = &mut shared.virtual_shadows
        {
            // The holes in them may have other edges now.
            shadows.refine_all();
        }
        complete
    }

    /// Loads the tiles of everything that is in view. `uniform` describes the frame.
    fn wait_for_tiles(&mut self, uniform: FrameUniform) {
        let mut complete = 0;
        (self.clustered, self.flat, self.voxelized) = (false, false, false);
        // What was hidden in the last frame may not be any more.
        // And voxels need no tiles, but their meshes would once they are close.
        let [occlusion, voxels] =
            ["occlusion", "voxeltrees"].map(|name| Settings::bit(name).expect("a known technique"));
        for round in 0..MOST_TILE_ROUNDS {
            // Every pixel asks for another one of its tiles.
            self.write_frame(&FrameUniform {
                number: !round,
                settings: uniform.settings & !((occlusion | voxels) as u32),
                ..uniform
            });
            let mut encoder = self.device.create_command_encoder(&Default::default());
            if round == 0 {
                self.shared.visibility.cull(&mut encoder, &mut None);
            }
            self.draw_gbuffer(&mut encoder, &mut None, Part::Seen);
            gather_tiles(
                &mut self.shared.data,
                &self.targets,
                &mut encoder,
                &mut None,
            );
            self.queue.submit([encoder.finish()]);
            if let Some(tiles) = &self.shared.data.virtual_textures {
                tiles.submitted();
            }
            if let Err(error) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
                log::error!("could not wait for images: {error}");
                break;
            }
            complete = match self.update_tiles(true) {
                0 => 0,
                new => complete + new,
            };
            if complete >= COMPLETE_TILE_ROUNDS {
                break;
            }
        }
        self.write_frame(&uniform);
        self.shared.visibility.restart(&self.queue);
    }

    fn impostor_inputs(&self) -> impostors::Inputs<'_> {
        impostors::Inputs {
            device: &self.device,
            queue: &self.queue,
            scene: &self.scene,
            data: &self.shared.data,
            pipelines: (!self.shared.data.has_tiles()).then_some(&self.gbuffer_pipelines),
            formats: gbuffer_formats(&self.scene.graphs, false),
            depth_format: DEPTH_FORMAT,
            frame_buffer: &self.shared.frame_buffer,
            visibility: &self.shared.visibility,
        }
    }

    fn voxel_inputs(&self) -> voxels::Inputs<'_> {
        let (graphs, tiles) = (&self.scene.graphs, self.shared.data.has_tiles());
        let mut source = with_extra(graphs, include_str!("shaders/voxels.wgsl"));
        if tiles {
            source = source.replace("//#tiles ", "");
        }
        voxels::Inputs {
            device: &self.device,
            queue: &self.queue,
            scene: &self.scene,
            data: &self.shared.data,
            formats: gbuffer_formats(graphs, tiles),
            depth_format: DEPTH_FORMAT,
            source,
            frame_buffer: &self.shared.frame_buffer,
            visibility: &self.shared.visibility,
        }
    }

    /// Makes the voxels that distant leaves are drawn as.
    fn prepare_voxels(&mut self) {
        let known = self.shared.voxels.take();
        let inputs = self.voxel_inputs();
        let mut voxels = known.unwrap_or_else(|| VoxelTrees::new(&inputs));
        voxels.prepare(&inputs, !self.builds_in_background);
        self.shared.voxels = Some(voxels);
    }

    /// Tells the impostors about an edited scene, or about other images.
    fn update_impostors(&mut self, new_pipelines: bool) {
        if let Some(mut impostors) = self.shared.impostors.take() {
            let inputs = self.impostor_inputs();
            if new_pipelines {
                impostors.replace_pipelines(&inputs);
            }
            impostors.scene_changed(&inputs);
            self.shared.impostors = Some(impostors);
        }
    }

    /// Takes the pictures that impostors need.
    fn take_pictures(&mut self) {
        let known = self.shared.impostors.take();
        let inputs = self.impostor_inputs();
        let mut impostors = known.unwrap_or_else(|| Impostors::new(&inputs));
        impostors.take_pictures(&inputs, !self.builds_in_background);
        self.shared.impostors = Some(impostors);
    }

    /// True if virtualized geometry can draw this frame.
    fn prepare_clusters(&mut self) -> bool {
        let (device, graphs) = (&self.device, &self.scene.graphs);
        let shared = &mut self.shared;
        let virtualized = shared.virtualized.get_or_insert_with(|| {
            let tiles = shared.data.virtual_textures.is_some();
            let (draw, resolve) = create_cluster_pipelines(device, graphs, tiles);
            VirtualizedGeometry::new(device, draw, resolve)
        });
        let is_ready = virtualized.is_ready(
            device,
            &self.scene,
            &shared.data,
            &shared.frame_buffer,
            !self.builds_in_background,
        );
        if is_ready {
            virtualized.fit(device, &shared.data, self.targets.size);
        }
        is_ready
    }

    /// False while something that the last frame was to use is still made in the background.
    pub fn is_ready(&self) -> bool {
        let shared = &self.shared;
        let voxels = shared.voxels.as_ref().filter(|_| self.voxelized);
        let impostors = shared.impostors.as_ref().filter(|_| self.flat);
        !self.makes_clusters
            && voxels.is_none_or(VoxelTrees::is_ready)
            && impostors.is_none_or(|impostors| impostors.is_ready(&shared.data))
    }

    /// Chooses the probes to light in this frame. The first time, lights all of them.
    fn start_probes(&mut self, mut uniform: FrameUniform, frame: &Frame, still: bool) {
        let shared = &mut self.shared;
        let (Some(probes), Some(world)) = (&mut shared.probes, &mut shared.world) else {
            return;
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        probes.follow(frame.settings, frame.time);
        let place = frame.camera.position;
        let turns = self.bends_in_turns.then_some(place);
        world.follow(
            &mut encoder,
            &self.scene,
            &shared.data,
            place,
            frame.time,
            turns,
        );
        self.queue.submit([encoder.finish()]);
        let write = |uniform: &FrameUniform| {
            let bytes = bytemuck::bytes_of(uniform);
            self.queue.write_buffer(&shared.frame_buffer, 0, bytes);
        };
        let number = uniform.number;
        for turn in 0..probes.first_turns() {
            uniform.probe_turn = probes.next_turn(true);
            // Different rays every time, also from those of the next frames.
            uniform.number = !turn;
            write(&uniform);
            let mut encoder = self.device.create_command_encoder(&Default::default());
            probes.update(&mut encoder, &mut None);
            self.queue.submit([encoder.finish()]);
        }
        uniform.number = number;
        uniform.probe_turn = if frame.settings.has("demandprobes") {
            probes.next_choice(still, shared.data.object_count, self.savings.light_gap)
        } else {
            probes.next_turn(still)
        };
        write(&uniform);
    }

    fn draw_gbuffer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
        part: Part,
    ) {
        let (from_behind, late) = (part == Part::FromBehind, part == Part::Late);
        let name = if late { "gbuffer late" } else { "gbuffer" };
        let glow = self.scene.graphs.glow.then_some(&self.targets.glow);
        let wanted = self.targets.wanted.as_ref().map(|wanted| &wanted.view);
        let traits = self.scene.graphs.traits.then_some(&self.targets.traits);
        let views = self.targets.gbuffer.iter().chain(glow).chain(traits);
        let views = views.chain(wanted);
        let color_attachments = views.map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: match late {
                        true => wgpu::LoadOp::Load,
                        false => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    },
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let color_attachments: Vec<_> = color_attachments.collect();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(name),
            color_attachments: &color_attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.targets.depth,
                depth_ops: Some(wgpu::Operations {
                    // Depth is reversed: 1 is close and 0 is infinitely far away.
                    load: match late {
                        true => wgpu::LoadOp::Load,
                        false => wgpu::LoadOp::Clear(0.0),
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render(name)),
            ..Default::default()
        });
        // Those seen from behind belong to path tracing, which has every mesh.
        let flat = self.flat
            && match self.targets.pyramid {
                Some(_) => late,
                None => part == Part::Seen,
            };
        if let Some(impostors) = self.shared.impostors.as_ref().filter(|_| flat) {
            impostors.draw(&mut pass);
        }
        let voxelized = self.voxelized && part == Part::Seen;
        if let Some(voxels) = self.shared.voxels.as_ref().filter(|_| voxelized) {
            voxels.draw(&mut pass);
        }
        if let Some(glass) = self.targets.glass.as_ref().filter(|_| from_behind) {
            glass.draw_surfaces(&mut pass, &self.scene, &self.shared.data);
        }
        let virtualized = self.shared.virtualized.as_ref();
        if let Some(virtualized) = virtualized.filter(|_| self.clustered && !from_behind) {
            virtualized.draw(&mut pass);
            // What is far away or simple is drawn below.
        }
        let view = if late {
            visibility::LATE
        } else {
            visibility::CAMERA
        };
        let apart = self.apart.as_ref().zip(self.apart_bindings.as_ref());
        let apart = apart.filter(|_| !from_behind);
        let graphs = &self.scene.graphs;
        if let Some((apart, [bindings, _])) = apart {
            pass.set_pipeline(&apart.later);
            pass.set_bind_group(0, bindings, &[]);
            let shared = &self.shared;
            let fits = |batch: &Batch| apart::fits(batch, graphs);
            (shared.visibility).draw(&mut pass, &shared.data, view, fits);
        }
        for kind in 0..self.gbuffer_pipelines.len() {
            // The second doesn't leave out either side.
            let pipeline = if from_behind { kind.max(1) } else { kind };
            pass.set_pipeline(&self.gbuffer_pipelines[pipeline]);
            pass.set_bind_group(0, &self.gbuffer_bindings[pipeline], &[]);
            let shared = &self.shared;
            shared
                .visibility
                .draw(&mut pass, &shared.data, view, |batch| {
                    let batch_kind = match (batch.cutout, batch.two_sided) {
                        (true, _) => 2,
                        (false, two_sided) => usize::from(two_sided),
                    };
                    batch_kind == kind && (apart.is_none() || !apart::fits(batch, graphs))
                });
        }
    }

    /// Gets everything ready for materials that are worked out later, if there are any.
    fn prepare_apart(&mut self) {
        self.apart_bindings = None;
        let (shared, graphs) = (&self.shared, &self.scene.graphs);
        if !self.savings.apart || shared.data.has_tiles() || !apart::is_needed(&shared.data, graphs)
        {
            return;
        }
        let device = &self.device;
        let apart = self
            .apart
            .get_or_insert_with(|| Apart::new(device, graphs, later_pipeline(device, graphs)));
        let targets = &mut self.targets;
        let directions = &targets.gbuffer[1];
        let notes =
            (targets.notes).get_or_insert_with(|| gfx::copy_of(device, "notes", directions));
        self.apart_bindings = Some([
            bind_with_vertices(device, &apart.later, shared),
            apart.bind(
                device,
                &shared.frame_buffer,
                &shared.data,
                notes,
                &targets.depth,
            ),
        ]);
    }

    /// Works out the materials that `draw_gbuffer` left for later.
    fn finish_gbuffer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let (Some(apart), Some([_, bindings]), Some(notes)) =
            (&self.apart, &self.apart_bindings, &self.targets.notes)
        else {
            return;
        };
        let targets = &self.targets;
        gfx::copy(encoder, &targets.gbuffer[1], notes);
        let graphs = &self.scene.graphs;
        let [color, directions, _] = targets.gbuffer.each_ref().map(gfx::draw_on);
        let mut attachments = vec![color, directions, None];
        attachments.extend(graphs.glow.then(|| gfx::draw_on(&targets.glow)));
        attachments.extend(graphs.traits.then(|| gfx::draw_on(&targets.traits)));
        let name = "ground materials";
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(name),
            color_attachments: &attachments,
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render(name)),
            ..Default::default()
        });
        apart.finish(&mut pass, bindings);
    }

    /// Makes the lit picture ready for the screen.
    pub fn tonemap(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        profiler: &mut Option<&mut Profiler>,
    ) {
        self.tonemap_from(&self.targets.tonemap, encoder, output, profiler);
    }

    /// Prepares `tonemap_from` for another picture than its own.
    pub fn bind_tonemap(&self, device: &wgpu::Device, hdr: &wgpu::TextureView) -> Shown {
        bind_tonemap(device, &self.shared, &self.targets.exposure, hdr)
    }

    /// The same as `tonemap`, for a picture from `bind_tonemap`.
    pub fn tonemap_from(
        &self,
        picture: &Shown,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        profiler: &mut Option<&mut Profiler>,
    ) {
        if self.measures {
            picture
                .meter
                .measure(encoder, &self.shared.exposure, profiler);
        }
        let film = &self.shared.film;
        let bindings = (picture.lit).prepare(&self.device, film, self.glows, encoder, profiler);
        let mut show = |pipeline, view, name: &'static str| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(name),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: profiler.as_mut().map(|profiler| profiler.render(name)),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            pass.draw(0..3, 0..1);
        };
        show(&film.tonemap, output, "tonemap");
        if let Some(brighter) = self.brighter_than(output) {
            show(&brighter.tonemap, &brighter.picture, "hdr picture");
        }
    }

    /// Everything that is drawn to `output` is also drawn to `picture`, as a screen shows it that gets
    /// `white` times as bright as the white of a page. Without a picture, that ends.
    pub fn show_brighter(
        &mut self,
        output: &wgpu::TextureView,
        picture: Option<&wgpu::TextureView>,
        white: f32,
    ) {
        let Some(picture) = picture else {
            self.brighter = None;
            return;
        };
        let (output, picture) = (output.clone(), picture.clone());
        self.brighter = Some(match self.brighter.take() {
            Some(known) => Brighter {
                output,
                picture,
                white,
                ..known
            },
            None => Brighter {
                output,
                picture,
                white,
                tonemap: self.shared.film.bright(&self.device),
                grid: create_grid_pipeline(&self.device, &self.shared.grid_layout, HDR_FORMAT),
            },
        });
    }

    /// Changes how bright the screen gets in what was written for an earlier frame.
    pub fn follow_screen(&self, uniform: &mut FrameUniform) {
        uniform.look[2].y = self.white();
    }

    fn white(&self) -> f32 {
        self.brighter.as_ref().map_or(1.0, |one| one.white)
    }

    fn brighter_than(&self, output: &wgpu::TextureView) -> Option<&Brighter> {
        (self.brighter.as_ref()).filter(|brighter| brighter.output == *output)
    }

    fn draw_grid(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("grid"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.targets.grid, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: UVec2,
        settings: Settings,
        shared: &Shared,
        extra: Extra,
    ) -> Self {
        // It decides itself how large it wants the picture.
        let scaler = (shared.dlss.as_ref())
            .filter(|_| settings.has("upscaling"))
            .and_then(|dlss| {
                let place = match settings.dlss {
                    dlss::Use::Off => return None,
                    dlss::Use::Chosen => dlss::mode(settings.scale),
                    dlss::Use::Auto => dlss::automatic(output),
                };
                dlss.scaler(queue, output, place)
            });
        let size = (scaler.as_ref())
            .map_or(output * settings.drawn_at() / 100, dlss::Scaler::size)
            .max(UVec2::ONE);
        let texture =
            |label, format, usage| gfx::texture(device, label, size.into(), format, usage);
        let gbuffer =
            // Copied to put decals and water on.
            GBUFFER_FORMATS.map(|format| texture("gbuffer", format, Usage::RENDER_ATTACHMENT | Usage::COPY_SRC));
        let drawn = Usage::RENDER_ATTACHMENT | Usage::COPY_SRC;
        let depth = texture("depth", DEPTH_FORMAT, drawn);
        let hdr = texture("hdr", HDR_FORMAT, Usage::STORAGE_BINDING | drawn);
        let usage = Usage::STORAGE_BINDING;
        let upscaler = settings.has("upscaling").then(|| {
            let large = |usage| gfx::texture(device, "upscaled", output.into(), HDR_FORMAT, usage);
            if let Some(scaler) = scaler {
                let large = large(Usage::STORAGE_BINDING);
                return (Upscales::Dlss(Box::new(scaler)), large);
            }
            let metal_fx = (!shared.metal_fx_failed).then(|| Upscaler::new(device, size, output));
            if let Some(upscaler) = metal_fx.flatten() {
                let large = large(Usage::STORAGE_BINDING | Usage::RENDER_ATTACHMENT);
                clear_through_wgpu(device, queue, &large);
                return (Upscales::MetalFx(upscaler), large);
            }
            let large = large(Usage::STORAGE_BINDING | Usage::COPY_SRC);
            let inputs = [&hdr, &depth, &gbuffer[2]];
            let (frame, sampler) = (&shared.frame_buffer, &shared.linear_sampler);
            let pipeline =
                (shared.upscale_pipeline).get_or_init(|| upscaler::Own::pipeline(device));
            let own = upscaler::Own::new(device, pipeline, frame, sampler, inputs, &large);
            (Upscales::Own(own), large)
        });
        let half = size.map(|side| side.div_ceil(2)).into();
        let raw_occlusion = gfx::texture(device, "raw occlusion", half, Format::R32Float, usage);
        let occlusion = texture("occlusion", Format::R32Float, usage);
        let frame_buffer = &shared.frame_buffer;
        let gtao = gfx::bind(
            device,
            &shared.gtao_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(&gbuffer[1])),
                (2, view(&depth)),
                (3, view(&raw_occlusion)),
            ],
        );
        let blur = gfx::bind(
            device,
            &shared.blur_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(&raw_occlusion)),
                (2, view(&depth)),
                (3, view(&occlusion)),
            ],
        );
        let [glow, traits] = extra.create(device, size);
        let on = settings.has("reflections");
        let reflections = shared.reflections.as_ref().filter(|_| on).map(|pipelines| {
            let inputs = reflections::Inputs {
                frame_buffer,
                depth: &depth,
                normal: &gbuffer[1],
                motion: &gbuffer[2],
                lit: &hdr,
            };
            let traces = settings.has("rayreflections") && shared.world.is_some();
            Reflections::new(device, pipelines, size, inputs, traces)
        });
        let nothing_known =
            gfx::texture(device, "nothing known", (1, 1), HDR_FORMAT, Usage::empty());
        let mirrored = (reflections.as_ref()).map_or(&nothing_known, Reflections::mirrored);
        let views = shared.visibility.views();
        let many_lights = (shared.many_lights.as_ref().zip(shared.world.as_ref()))
            .filter(|_| settings.has("manylights"))
            .map(|(pipelines, world)| {
                let inputs = many_lights::Inputs {
                    data: &shared.data,
                    world,
                    frame_buffer,
                    clusters: &shared.clusters,
                    views: &views,
                    gbuffer: &gbuffer,
                    depth: &depth,
                    traits: &traits,
                };
                ManyLights::new(device, pipelines, size, inputs)
            });
        let part = (many_lights.as_ref()).map_or(&nothing_known, |known| &known.light);
        let sun = (shared.virtual_shadows.as_ref())
            .filter(|_| wants_virtual_shadows(settings))
            .map(|shadows| {
                let (normal, depth) = (&gbuffer[1], &depth);
                virtual_shadows::Target::new(device, shadows, size, frame_buffer, normal, depth)
            });
        let pyramid = (shared.occlusion.as_ref())
            .filter(|_| settings.has("occlusion"))
            .map(|pipelines| Pyramid::new(device, pipelines, size, &depth));
        let air = settings.has("volumetrics").then(|| Air::new(device, size));
        let sun_part = sun.as_ref().map_or(&nothing_known, |sun| &sun.part);
        let lit = air.as_ref().map_or(&hdr, |air| &air.lit);
        let matte = subsurface::matte_light(device, size, settings.has("subsurface"));
        let lighting = bind_lighting(
            device,
            shared,
            &gbuffer,
            [&glow, &traits],
            &depth,
            &occlusion,
            mirrored,
            part,
            sun_part,
            lit,
            &matte,
        );
        let shown = upscaler.as_ref().map_or(&hdr, |(_, output)| output);
        let lens = (shared.lens.as_ref())
            .filter(|_| lens::is_wanted(settings))
            .map(|pipelines| {
                let inputs = lens::Inputs {
                    frame_buffer,
                    sampler: &shared.linear_sampler,
                    picture: shown,
                    depth: &depth,
                    motion: &gbuffer[2],
                };
                let size = if upscaler.is_some() { output } else { size };
                Lens::new(device, pipelines, size, settings, inputs)
            });
        let shown = lens.as_ref().map_or(shown, |lens| &lens.shown);
        let exposure = Exposure::new(device);
        let tonemap = bind_tonemap(device, shared, &exposure, shown);
        let grid = gfx::bind(
            device,
            &shared.grid_layout,
            &[(0, frame_buffer.as_entire_binding()), (1, view(&depth))],
        );
        Self {
            size,
            settings,
            images: shared.data.colors.clone(),
            probes_made: shared.probes_made,
            has_lamp_shadows: shared.lamp_shadows.is_on(),
            upscaler,
            gbuffer,
            glow,
            traits,
            wanted: None,
            depth,
            hdr,
            occlusion,
            gtao,
            blur,
            lighting,
            demand: None,
            notes: None,
            reflections,
            many_lights,
            pyramid,
            air,
            decals: None,
            wetting: None,
            matte,
            subsurface: None,
            water: None,
            glass: None,
            sun,
            has_history: false,
            nothing_known,
            tonemap,
            lens,
            exposure,
            grid,
        }
    }

    /// Again, for when `shared` has new buffers.
    fn bind_lighting(&self, device: &wgpu::Device, shared: &Shared) -> wgpu::BindGroup {
        bind_lighting(
            device,
            shared,
            &self.gbuffer,
            [&self.glow, &self.traits],
            &self.depth,
            &self.occlusion,
            (self.reflections.as_ref()).map_or(&self.nothing_known, Reflections::mirrored),
            (self.many_lights.as_ref()).map_or(&self.nothing_known, |known| &known.light),
            (self.sun.as_ref()).map_or(&self.nothing_known, |sun| &sun.part),
            (self.air.as_ref()).map_or(&self.hdr, |air| &air.lit),
            &self.matte,
        )
    }

    fn bind_demand(&mut self, device: &wgpu::Device, shared: &Shared) {
        let known = shared.probes.as_ref().zip(shared.demand_pipeline.as_ref());
        self.demand = known.map(|(probes, pipeline)| {
            let probes = &probes.textures;
            let resources = [
                (0, shared.frame_buffer.as_entire_binding()),
                (1, view(&self.gbuffer[0])),
                (2, view(&self.gbuffer[1])),
                (3, view(&self.depth)),
                (4, view(&self.hdr)),
                (14, view(&probes.distance)),
                (15, probes.states.as_entire_binding()),
                (16, wgpu::BindingResource::Sampler(&shared.linear_sampler)),
                (28, probes.demand.as_entire_binding()),
            ];
            gfx::bind(device, &pipeline.get_bind_group_layout(0), &resources)
        });
    }

    fn bind_many_lights(&mut self, device: &wgpu::Device, shared: &Shared) {
        let known = shared.many_lights.as_ref().zip(shared.world.as_ref());
        if let (Some(lights), Some((pipelines, world))) = (&mut self.many_lights, known) {
            let inputs = many_lights::Inputs {
                data: &shared.data,
                world,
                frame_buffer: &shared.frame_buffer,
                clusters: &shared.clusters,
                views: &shared.visibility.views(),
                gbuffer: &self.gbuffer,
                depth: &self.depth,
                traits: &self.traits,
            };
            lights.bind_again(device, pipelines, inputs);
        }
    }
}

/// For a texture that something else than `wgpu` writes to, like MetalFX. `wgpu` can't see
/// those writes, so it would take the texture for empty, and clear it before it is first read.
fn clear_through_wgpu(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::TextureView) {
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: texture,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    queue.submit([encoder.finish()]);
}

#[expect(
    clippy::too_many_arguments,
    reason = "each is one texture that it reads"
)]
fn bind_lighting(
    device: &wgpu::Device,
    shared: &Shared,
    gbuffer: &[wgpu::TextureView; 3],
    [glow, traits]: [&wgpu::TextureView; 2],
    depth: &wgpu::TextureView,
    occlusion: &wgpu::TextureView,
    mirrored: &wgpu::TextureView,
    lamp_part: &wgpu::TextureView,
    sun_part: &wgpu::TextureView,
    hdr: &wgpu::TextureView,
    matte: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let probes = match &shared.probes {
        Some(probes) => &probes.textures,
        None => &shared.no_probes,
    };
    let sampler = wgpu::BindingResource::Sampler;
    gfx::bind(
        device,
        &shared.lighting_pipeline.get_bind_group_layout(0),
        &[
            (0, shared.frame_buffer.as_entire_binding()),
            (1, view(&gbuffer[0])),
            (2, view(&gbuffer[1])),
            (3, view(depth)),
            (4, shared.data.lights.as_entire_binding()),
            (20, view(&shared.panorama.view)),
            (21, sampler(&shared.panorama.sampler)),
            (5, view(&shared.reflection_table)),
            (6, sampler(&shared.linear_sampler)),
            (7, view(hdr)),
            (8, shared.visibility.views()),
            (9, view(&shared.shadows.map)),
            (10, sampler(&shared.shadows.sampler)),
            (11, shared.clusters.as_entire_binding()),
            (12, view(occlusion)),
            (13, view(&probes.light)),
            (14, view(&probes.distance)),
            (15, probes.states.as_entire_binding()),
            (16, sampler(&shared.linear_sampler)),
            (17, view(&shared.lamp_shadows.map)),
            (18, view(glow)),
            (19, view(mirrored)),
            (22, view(lamp_part)),
            (23, view(sun_part)),
            (24, view(&shared.cloud_noise.texture)),
            (25, sampler(&shared.cloud_noise.sampler)),
            (26, view(matte)),
            (27, view(traits)),
        ],
    )
}

fn bind_with_vertices(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    shared: &Shared,
) -> wgpu::BindGroup {
    let resources = [
        (0, shared.frame_buffer.as_entire_binding()),
        (1, shared.data.objects.as_entire_binding()),
        (3, shared.visibility.visible()),
        (13, shared.visibility.copies()),
        (4, shared.data.uvs.as_entire_binding()),
        (9, shared.data.vertices.as_entire_binding()),
    ];
    gfx::bind(device, &pipeline.get_bind_group_layout(0), &resources)
}

fn bind_gbuffer(
    device: &wgpu::Device,
    pipelines: &[wgpu::RenderPipeline; 3],
    shared: &Shared,
) -> [wgpu::BindGroup; 3] {
    let tracks = &shared.data.tracks;
    pipelines.each_ref().map(|pipeline| {
        let mut resources = vec![
            (0, shared.frame_buffer.as_entire_binding()),
            (1, shared.data.objects.as_entire_binding()),
            (2, shared.data.materials.as_entire_binding()),
            (3, shared.visibility.visible()),
            (13, shared.visibility.copies()),
            (4, shared.data.uvs.as_entire_binding()),
            (8, shared.data.parameters.as_entire_binding()),
            (9, shared.data.vertices.as_entire_binding()),
        ];
        resources.extend(shared.data.image_bindings([5, 6, 7]));
        if tracks.is_made() {
            resources.push((40, tracks.buffer.as_entire_binding()));
        }
        gfx::bind(device, &pipeline.get_bind_group_layout(0), &resources)
    })
}

/// What the G-buffer has only if some material needs it.
#[derive(Clone, Copy, PartialEq)]
struct Extra {
    glow: bool,
    traits: bool,
    soft: bool,
}

impl Extra {
    fn of(graphs: &Graphs) -> Self {
        Self {
            glow: graphs.glow,
            traits: graphs.traits,
            soft: graphs.soft,
        }
    }

    /// The textures for the glow and the traits, each a single pixel if it isn't needed.
    fn create(self, device: &wgpu::Device, size: UVec2) -> [wgpu::TextureView; 2] {
        let texture = |label, is_on, format| {
            let size = if is_on { size } else { UVec2::ONE };
            gfx::texture(device, label, size.into(), format, Usage::RENDER_ATTACHMENT)
        };
        [
            texture("glow", self.glow, HDR_FORMAT),
            texture("traits", self.traits, TRAITS_FORMAT),
        ]
    }
}

fn gather_tiles(
    data: &mut SceneData,
    targets: &Targets,
    encoder: &mut wgpu::CommandEncoder,
    profiler: &mut Option<&mut Profiler>,
) {
    if let (Some(tiles), Some(wanted)) = (&mut data.virtual_textures, &targets.wanted) {
        tiles.gather(encoder, profiler, wanted);
    }
}

/// Again, for other graphs, or images in tiles or not any more. Returns the G-buffer's.
fn replace_pipelines(
    device: &wgpu::Device,
    graphs: &Graphs,
    shared: &mut Shared,
) -> [wgpu::RenderPipeline; 3] {
    let tiles = shared.data.virtual_textures.is_some();
    shared.shadows.graphs_replaced(device, graphs, tiles);
    if let Some(virtualized) = &mut shared.virtualized {
        let (draw, resolve) = create_cluster_pipelines(device, graphs, tiles);
        virtualized.replace_pipelines(draw, resolve);
    }
    if let Some(impostors) = &mut shared.impostors {
        impostors.shaders_changed();
    }
    create_gbuffer_pipelines(device, graphs, tiles)
}

const VERTICES: wgpu::VertexBufferLayout = wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
};

/// See `Renderer::gbuffer_pipelines`. With `tiles`, images are read as virtual_textures.rs keeps them.
pub fn create_gbuffer_pipelines(
    device: &wgpu::Device,
    graphs: &Graphs,
    tiles: bool,
) -> [wgpu::RenderPipeline; 3] {
    let source = gbuffer_source(graphs);
    let module = gfx::material_shader(device, "gbuffer", graphs, &source, tiles);
    gbuffer_pipelines_of(device, graphs, tiles, &module, "vs_main", &[Some(VERTICES)])
}

/// Draws what has its material worked out later. See apart.rs.
fn later_pipeline(device: &wgpu::Device, graphs: &Graphs) -> wgpu::RenderPipeline {
    let code = graphs.code_of(|_| false);
    let module = gfx::shader_with(device, "gbuffer for later", &code, &gbuffer_source(graphs));
    let formats = gbuffer_formats(graphs, false);
    let entries = ("vs_main", "fs_later");
    let cull_mode = Some(wgpu::Face::Back);
    create_gbuffer_pipeline(
        device,
        &module,
        cull_mode,
        entries,
        &[Some(VERTICES)],
        &formats,
    )
}

/// The same for the clusters of virtualized geometry, which read their own vertices. And the one for
/// clusters of tiny triangles, if the graphics card can draw those with a shader.
fn create_cluster_pipelines(
    device: &wgpu::Device,
    graphs: &Graphs,
    tiles: bool,
) -> ([wgpu::RenderPipeline; 3], Option<wgpu::RenderPipeline>) {
    let source = virtualized_geometry::draw_source(&gbuffer_source(graphs));
    let module = gfx::material_shader(device, "clusters", graphs, &source, tiles);
    let draw = gbuffer_pipelines_of(device, graphs, tiles, &module, "vs_cluster", &[]);
    // The marks in soft ground are one more.
    let most = device.limits().max_storage_buffers_per_shader_stage;
    let fits = SmallTriangles::is_possible(device)
        && (!graphs.soft || most > virtualized_geometry::small::BUFFERS);
    let resolve = fits.then(|| {
        let source = virtualized_geometry::resolve_source(&source);
        let module = gfx::material_shader(device, "small clusters", graphs, &source, tiles);
        let entries = ("vs_picture", "fs_small");
        let formats = gbuffer_formats(graphs, tiles);
        create_gbuffer_pipeline(device, &module, None, entries, &[], &formats)
    });
    (draw, resolve)
}

pub fn gbuffer_source(graphs: &Graphs) -> String {
    let source = with_extra(graphs, include_str!("shaders/gbuffer.wgsl"));
    match graphs.soft {
        true => format!("//#use tracks\n{source}"),
        false => source,
    }
}

/// Lets a shader write only those textures of the G-buffer that some material needs.
pub fn with_extra(graphs: &Graphs, source: &str) -> String {
    let mut source = source.to_owned();
    if graphs.glow {
        source = source.replace("//#glow ", "");
    } else {
        // What comes after takes the place of the light that is missing.
        source = source.replace("@location(4) traits", "@location(3) traits");
    }
    if graphs.traits {
        source = source.replace("//#traits ", "");
    }
    let last = 3 + u32::from(graphs.glow) + u32::from(graphs.traits);
    source.replace("@location(5) wanted", &format!("@location({last}) wanted"))
}

pub fn gbuffer_formats(graphs: &Graphs, tiles: bool) -> Vec<Format> {
    let extra = [
        graphs.glow.then_some(HDR_FORMAT),
        graphs.traits.then_some(TRAITS_FORMAT),
        tiles.then_some(WANTED_FORMAT),
    ];
    let all = GBUFFER_FORMATS.into_iter();
    all.chain(extra.into_iter().flatten()).collect()
}

fn gbuffer_pipelines_of(
    device: &wgpu::Device,
    graphs: &Graphs,
    tiles: bool,
    module: &wgpu::ShaderModule,
    vertex: &str,
    buffers: &[Option<wgpu::VertexBufferLayout>],
) -> [wgpu::RenderPipeline; 3] {
    let formats = gbuffer_formats(graphs, tiles);
    [
        (Some(wgpu::Face::Back), "fs_main"),
        (None, "fs_main"),
        (None, "fs_cutout"),
    ]
    .map(|(cull_mode, fragment)| {
        let entries = (vertex, fragment);
        create_gbuffer_pipeline(device, module, cull_mode, entries, buffers, &formats)
    })
}

/// The lamps that reach each block of the view.
fn create_clusters(
    device: &wgpu::Device,
    pipeline: &wgpu::ComputePipeline,
    frame_buffer: &wgpu::Buffer,
    data: &SceneData,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let clusters = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("clusters"),
        // One bit for each lamp, in groups of 32.
        size: u64::from(CLUSTERS * data.light_count.div_ceil(32).max(1)) * 4,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let bindings = gfx::bind(
        device,
        &pipeline.get_bind_group_layout(0),
        &[
            (0, frame_buffer.as_entire_binding()),
            (1, data.lights.as_entire_binding()),
            (2, clusters.as_entire_binding()),
        ],
    );
    (clusters, bindings)
}

fn create_gbuffer_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    cull_mode: Option<wgpu::Face>,
    (vertex, fragment): (&str, &str),
    buffers: &[Option<wgpu::VertexBufferLayout>],
    formats: &[Format],
) -> wgpu::RenderPipeline {
    let targets: Vec<_> = formats
        .iter()
        .map(|format| Some((*format).into()))
        .collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("gbuffer"),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_grid_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: Format,
) -> wgpu::RenderPipeline {
    let source = include_str!("shaders/grid.wgsl");
    let target = wgpu::ColorTargetState {
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        ..format.into()
    };
    gfx::picture_pipeline(device, "grid", source, "fs_main", layout, target)
}

fn bind_tonemap(
    device: &wgpu::Device,
    shared: &Shared,
    exposure: &Exposure,
    hdr: &wgpu::TextureView,
) -> Shown {
    let sampler = &shared.linear_sampler;
    let meter = Meter::new(device, &shared.exposure, exposure, hdr, sampler);
    let lit = film::Lit {
        frame_buffer: shared.frame_buffer.clone(),
        sampler: sampler.clone(),
        hdr: hdr.clone(),
        stops: exposure.state.clone(),
    };
    Shown {
        lit: film::Shown::new(device, &shared.film, lit),
        meter,
    }
}

/// Calculates once how glossy surfaces reflect their surroundings.
fn create_reflection_table(gpu: &Gpu, frame_buffer: &wgpu::Buffer) -> wgpu::TextureView {
    let size = (64, 64);
    let usage = Usage::STORAGE_BINDING;
    let table = gfx::texture(&gpu.device, "reflection table", size, HDR_FORMAT, usage);
    let source = include_str!("shaders/reflection_table.wgsl");
    let module = gfx::shader(&gpu.device, "reflection table", source);
    let pipeline = gfx::compute_pipeline(&gpu.device, "reflection table", &module, "main");
    let bindings = gfx::bind(
        &gpu.device,
        &pipeline.get_bind_group_layout(0),
        &[(0, frame_buffer.as_entire_binding()), (1, view(&table))],
    );
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    gfx::compute(
        &mut encoder,
        &mut None,
        "reflection table",
        &pipeline,
        &bindings,
        size,
    );
    gpu.queue.submit([encoder.finish()]);
    table
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        animation::{Clip, Easing, Key, Moves, Property, Track},
        camera::Camera,
        document::{Document, Library, LightType, Object, SHAPES, Shape},
        instancing::tests::repeating_crown,
        material_graph::{Blend, Graph, Kind, Shading, Value, tests::everything},
        materials::{ImageAsset, MaterialAsset, Source},
        path_settings::{Method, PathSettings},
        picture::{self, Canvas, Picture},
        reference::Live,
        sky::{Lighting, SkySettings, SkySource},
        solid::SharedSolid,
        tracks::{self, Mark},
    };

    const SIZE: UVec2 = UVec2::new(160, 90);

    /// A renderer that has only ever seen this document.
    fn fresh(gpu: &Gpu, library: &Library, document: &Document, size: UVec2) -> Renderer {
        let scene = library.scene(document, Moves::Game);
        Renderer::new(gpu, scene, picture::FORMAT, size)
    }

    fn draw(gpu: &Gpu, renderer: &mut Renderer, time: f32) -> Picture {
        // The random numbers of a frame depend on its number.
        renderer.number = 0;
        let canvas = Canvas::new(gpu, SIZE);
        let mut frame = frame(renderer, time);
        // Bounced light also shows what was there before. It has a test of its own.
        frame.settings.switch("gi", false);
        // So does upscaling, and MetalFX leaves its very first picture black.
        frame.settings.switch("upscaling", false);
        renderer.draw(&canvas.view, &frame, None);
        canvas.read(gpu).unwrap()
    }

    #[test]
    #[ignore = "needs a graphics card"]
    fn techniques_without_work_are_left_out() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let mut document = Document::default();
        document.world.fog = 0.0;
        (document.objects).retain(|object| object.shape != Shape::Lamp);
        let scene = Library::new().scene(&document, Moves::Nothing);
        let size = UVec2::new(160, 90);
        let picture = |settings: &str| {
            let mut renderer = Renderer::new(&gpu, scene.clone(), picture::FORMAT, size);
            let canvas = Canvas::new(&gpu, size);
            let frame = Frame {
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            (canvas.read(&gpu).unwrap(), renderer)
        };
        let plain = "sun+sky+shadows";
        let (without, _) = picture(plain);
        let (with, renderer) = picture(&format!(
            "{plain}+volumetrics+subsurface+film+wind+clusters+lights"
        ));
        assert!(renderer.targets.air.is_none() && renderer.targets.subsurface.is_none());
        assert!(without.difference(&with) < 0.01);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn lamps_cast_shadows() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let scene = crate::scenes::by_name("night").unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let canvas = Canvas::new(&gpu, SIZE);
        let [without, with] = [false, true].map(|on| {
            let mut frame = frame(&renderer, 0.0);
            frame.settings.switch("lampshadows", on);
            frame.settings.switch("upscaling", false);
            renderer.number = 0;
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        });
        assert!(with.sum() < without.sum());
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn every_lamp_casts_shadows() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let size = SIZE * 2;
        let scene = crate::scenes::by_name("night").unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let canvas = Canvas::new(&gpu, size);
        // Only the lamps, because the rest is not what this is about.
        let moment = |renderer: &Renderer, number: i32, settings: &str| {
            let time = 2.0 + number as f32 / 60.0;
            Frame {
                camera: (renderer.scene.path)(time),
                time,
                settings: Settings::parse(settings).unwrap(),
                grid: false,
            }
        };
        let mut pictures = Vec::new();
        for (name, settings) in [
            ("none", "none+lights+clusters"),
            ("maps", "none+lights+clusters+lampshadows"),
            ("rays", "none+lights+clusters+manylights"),
        ] {
            for number in -40..=0 {
                let frame = moment(&renderer, number, settings);
                renderer.draw(&canvas.view, &frame, None);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            }
            pictures.push((name, canvas.read(&gpu).unwrap()));
        }
        // The same moment, drawn once.
        let frame = moment(&renderer, 0, "none+lights+clusters+manylights");
        renderer.draw_settled(&canvas.view, &frame);
        pictures.push(("once", canvas.read(&gpu).unwrap()));
        let mut live = Live::new(&gpu, &renderer).unwrap();
        let paths = PathSettings {
            samples: 32,
            bounces: 0,
            denoise: false,
            ..PathSettings::default()
        };
        for _ in 0..10_000 {
            let frame = moment(&renderer, 0, "none+lights");
            live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            if live.samples().0 == paths.samples {
                break;
            }
        }
        let expected = canvas.read(&gpu).unwrap();
        let far: Vec<_> = (pictures.iter())
            .map(|(name, picture)| {
                save_for_a_look(picture, &format!("lamps-{name}"));
                let far = picture.difference(&expected);
                println!("from the path tracer: {name} {far}");
                far
            })
            .collect();
        save_for_a_look(&expected, "lamps-traced");
        // Most of what is left are edges, which are smooth when path traced.
        assert!(far[2] < far[1] && far[1] < far[0]);
        assert!(far[3] < far[1]);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn light_bounces_far_from_the_camera() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let library = Library::new();
        // A white wall, 100 m away and in its own shade, behind a floor that the sun shines on.
        let tint = |floor: [f32; 3]| {
            let mut document = Document::default();
            let lighting = Lighting {
                sun_height: 40.0,
                sun_direction: 180.0,
                fog: 0.0,
                ..Lighting::default()
            };
            document.world = lighting.world();
            document.objects.truncate(1);
            document.objects.extend(lighting.objects());
            document.objects[0].shape = Shape::Cube;
            document.objects[0].scale = Vec3::new(400.0, 1.0, 400.0);
            document.objects[0].position = Vec3::new(0.0, -0.5, 0.0);
            document.objects[0].color = floor;
            let mut wall = Object::new(Shape::Cube);
            wall.scale = Vec3::new(80.0, 40.0, 1.0);
            wall.position = Vec3::new(0.0, 20.0, -100.0);
            document.objects.push(wall);
            let mut renderer = fresh(&gpu, &library, &document, SIZE);
            let canvas = Canvas::new(&gpu, SIZE);
            let frame = Frame {
                camera: Camera::new(Vec3::new(0.0, 15.0, 0.0), Vec3::new(0.0, 10.0, -100.0)),
                settings: Settings::parse("none+sun+sky+shadows+gi").unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            let picture = canvas.read(&gpu).unwrap();
            let middle = picture.pixels()[(SIZE.y / 2 * SIZE.x + SIZE.x / 2) as usize];
            f32::from(middle[0]) / f32::from(middle[2]).max(1.0)
        };
        let (red, gray) = (tint([0.8, 0.05, 0.05]), tint([0.4; 3]));
        println!("red to blue above a red floor {red}, above a gray one {gray}");
        assert!(red > gray * 1.2, "{red}, {gray}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn simple_leaves_give_the_same_light() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        // Close trees with red leaves.
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend(Lighting::default().objects());
        document.objects[0].color = [0.8; 3];
        for number in 0..12 {
            let mut tree = Object::new(Shape::Tree);
            tree.color = [0.8, 0.1, 0.05];
            tree.position = Vec3::new(
                (number % 4) as f32 * 2.0 - 3.0,
                0.0,
                (number / 4) as f32 * -2.0,
            );
            document.objects.push(tree);
        }
        let library = Library::new();
        let crown = Arc::new(crate::mesh::tree(&mut crate::random::Random::new(1), 10_000).1);
        let scene = |document: &Document| {
            let mut scene = library.scene(document, Moves::Game);
            for mesh in &mut scene.meshes {
                if mesh.is_loose() {
                    *mesh = crown.clone();
                }
            }
            scene
        };
        let size = SIZE * 2;
        let mut renderer = Renderer::new(&gpu, scene(&document), picture::FORMAT, size);
        let canvas = Canvas::new(&gpu, SIZE * 2);
        let mut look = |settings: &str| {
            let frame = Frame {
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            // Other leaves start the light again.
            renderer.draw(&canvas.view, &frame, None);
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        let base = "none+sun+sky+shadows";
        let without = look(base);
        let exact = look(&format!("{base}+gi"));
        let simple = look(&format!("{base}+gi+simpleleaves"));
        save_for_a_look(&exact, "simple-leaves-without");
        save_for_a_look(&simple, "simple-leaves-with");
        let (far, all) = (simple.difference(&exact), without.difference(&exact));
        let again = look(&format!("{base}+gi")).difference(&exact);
        println!("simple leaves: {far}, real ones again: {again}, no bounced light: {all}");
        assert!(far > 0.0 && far < 0.15 * all, "{far}, {all}");
        assert!(again < 0.05 * all, "{again}, {all}");
        // The preview of a camera has no bounced light, and leaves that of the others alone.
        let with_demand = format!("{base}+gi+demandprobes+simpleleaves");
        let before = look(&with_demand);
        let settings = Settings::parse(base).unwrap();
        let mut side = renderer.side(SIZE, settings);
        let small = Canvas::new(&gpu, SIZE);
        let frame_of = |renderer: &Renderer, settings: &str| Frame {
            settings: Settings::parse(settings).unwrap(),
            ..frame(renderer, 0.0)
        };
        let made = renderer.shared.probes_made;
        renderer.swap(&mut side);
        renderer.draw(&small.view, &frame_of(&renderer, base), None);
        renderer.swap(&mut side);
        renderer.draw(&canvas.view, &frame_of(&renderer, &with_demand), None);
        assert_eq!(renderer.shared.probes_made, made);
        assert!(canvas.read(&gpu).unwrap().difference(&before) < 0.05 * all);
        // An edit that gives the leaves another color, and one that takes trees away.
        for count in [15, 7] {
            document.objects.truncate(count);
            document.objects[3].color = [0.1, 0.1, 0.9];
            assert!((renderer.edit(scene(&document), 0.0)).is_ok());
            let frame = Frame {
                settings: Settings::parse(&format!("{base}+gi+simpleleaves")).unwrap(),
                ..frame(&renderer, 0.0)
            };
            for _ in 0..120 {
                renderer.draw(&canvas.view, &frame, None);
            }
            let edited = canvas.read(&gpu).unwrap();
            let mut new = Renderer::new(&gpu, scene(&document), picture::FORMAT, size);
            new.draw(&canvas.view, &frame, None);
            let far = edited.difference(&canvas.read(&gpu).unwrap());
            println!("after an edit: {far}");
            // As much as with real leaves: see `bounced_light_follows_edits`.
            assert!(far < 2.0, "{far}");
        }
        // Everything else is kept when only the holes get another size, but not the simple leaves.
        let mut with_holes = |cutoff: f32| {
            let mut scene = scene(&document);
            for object in &scene.objects {
                if scene.meshes[object.mesh].is_loose() {
                    scene.materials[object.material].images.cutoff = cutoff;
                }
            }
            renderer.edit(scene, 0.0)
        };
        assert!(with_holes(0.5).is_ok());
        assert!(matches!(with_holes(0.6), Ok(Edit::Replaced)));
        assert!(matches!(with_holes(0.6), Ok(Edit::Kept)));
    }

    /// How far Many Lights is from the path tracer while the camera and some lamps move. They can show
    /// different scenes.
    fn many_lights_from_path_tracer(
        name: &str,
        [drawn, traced]: [&dyn Fn(&mut Scene); 2],
        samples: u32,
    ) -> f32 {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return 0.0;
        }
        let size = SIZE * 2;
        let new = |change: &dyn Fn(&mut Scene)| {
            let mut scene = crate::scenes::by_name("night").unwrap();
            change(&mut scene);
            Renderer::new(&gpu, scene, picture::FORMAT, size)
        };
        let mut renderer = new(drawn);
        let canvas = Canvas::new(&gpu, size);
        let moment = |renderer: &Renderer, number: i32, settings: &str| {
            let time = 2.0 + number as f32 / 60.0;
            Frame {
                camera: (renderer.scene.path)(time),
                time,
                settings: Settings::parse(settings).unwrap(),
                grid: false,
            }
        };
        for number in -40..=0 {
            let frame = moment(&renderer, number, "none+lights+clusters+manylights");
            renderer.draw(&canvas.view, &frame, None);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
        }
        let drawn = canvas.read(&gpu).unwrap();
        let mut renderer = new(traced);
        renderer.draw(&canvas.view, &moment(&renderer, 0, "none+lights"), None);
        let mut live = Live::new(&gpu, &renderer).unwrap();
        let paths = PathSettings {
            samples,
            bounces: 0,
            denoise: false,
            ..PathSettings::default()
        };
        for _ in 0..10_000 {
            let frame = moment(&renderer, 0, "none+lights");
            live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            if live.samples().0 == paths.samples {
                break;
            }
        }
        let expected = canvas.read(&gpu).unwrap();
        let far = drawn.difference(&expected);
        println!("{name}: {far}, sum {} of {}", drawn.sum(), expected.sum());
        save_for_a_look(&drawn, &format!("many-lights-{name}"));
        save_for_a_look(&expected, &format!("many-lights-{name}-traced"));
        far
    }

    /// A picture of lamps that shine only one way, over tiles that are rougher from left to right, in realtime
    /// and path traced, with only the light that comes straight from them.
    fn one_way_lamps(name: &str, kind: LightType, settings: &str, block: bool) -> f32 {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return 0.0;
        }
        let mut document = Document::default();
        document.objects.clear();
        for (row, metallic) in [(0, true), (1, false)] {
            for column in 0..5 {
                let mut tile = Object::new(Shape::Plane);
                tile.scale = Vec3::new(1.0, 1.0, 2.5);
                tile.position = Vec3::new(column as f32 - 2.0, 0.0, row as f32 * -2.5);
                (tile.roughness, tile.metallic) = (0.2 + 0.2 * column as f32, metallic);
                document.objects.push(tile);
            }
        }
        if block {
            let mut cube = Object::new(Shape::Cube);
            (cube.scale, cube.position) = (Vec3::splat(0.5), Vec3::new(0.6, 0.25, -1.5));
            document.objects.push(cube);
        }
        let mut lamp = Object::new(Shape::Lamp);
        lamp.set_light_type(kind);
        lamp.power = 20.0;
        // The edges of what it looks like are smooth only in the other picture.
        lamp.lamp_visible = false;
        lamp.position = Vec3::new(0.0, 1.3, -4.5);
        // Towards the camera, and down.
        lamp.rotation = Vec3::new(-30.0, 180.0, 0.0);
        if kind == LightType::Rectangle {
            lamp.scale = Vec3::new(2.6, 1.2, 1.0);
        }
        document.objects.push(lamp);
        let scene = Library::new().scene(&document, Moves::Game);
        let size = SIZE * 2;
        let canvas = Canvas::new(&gpu, size);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let moment = |settings: &str| Frame {
            camera: Camera::new(Vec3::new(0.3, 1.4, 3.2), Vec3::new(0.0, -1.0, -1.8)),
            time: 0.0,
            settings: Settings::parse(settings).unwrap(),
            grid: false,
        };
        for _ in 0..24 {
            renderer.draw(&canvas.view, &moment(settings), None);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
        }
        let drawn = canvas.read(&gpu).unwrap();
        save_for_a_look(&drawn, name);
        let mut live = Live::new(&gpu, &renderer).unwrap();
        let paths = PathSettings {
            samples: 512,
            bounces: 0,
            denoise: false,
            ..PathSettings::default()
        };
        while live.samples().0 < paths.samples {
            let frame = moment("none+lights");
            live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
        }
        let expected = canvas.read(&gpu).unwrap();
        save_for_a_look(&expected, &format!("{name}-traced"));
        let far = drawn.difference(&expected);
        println!("{name}: {far}, sum {} of {}", drawn.sum(), expected.sum());
        far
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn soft_ground_shows_what_was_pressed_into_it() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let mut document = Document::default();
        document
            .objects
            .retain(|object| object.shape != Shape::Cube);
        let ground = (document.objects.iter_mut()).find(|object| object.shape == Shape::Plane);
        let ground = ground.unwrap();
        (ground.soft, ground.color, ground.roughness) = (0.1, [0.75; 3], 0.9);
        ground.scale = Vec3::new(40.0, 1.0, 40.0);
        let level = ground.position.y;
        let library = Library::new();
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let new = |document: &Document| {
            let scene = library.scene(document, Moves::Game);
            Renderer::new(&gpu, scene, picture::FORMAT, size)
        };
        let moment = |from: Vec3, settings: &str| Frame {
            camera: Camera::new(from, Vec3::new(0.0, level, 0.0)),
            time: 0.0,
            settings: Settings::parse(settings).unwrap(),
            grid: false,
        };
        let near = Vec3::new(0.4, level + 1.5, 2.2);
        let look = |renderer: &mut Renderer, from: Vec3| {
            renderer.draw_settled(&canvas.view, &moment(from, "none+sun"));
            canvas.read(&gpu).unwrap()
        };
        let mut renderer = new(&document);
        let flat = look(&mut renderer, near);
        let step = |index: i32| {
            let place = Vec3::new(index as f32 * 0.35 - 1.05, level, (index % 2) as f32 * 0.25);
            Mark::new(
                tracks::Kind::Shoe,
                place,
                Vec3::X,
                Vec2::new(0.145, 0.055),
                1.0,
            )
        };
        for index in 0..7 {
            renderer.marks.add(step(index));
        }
        let place = Vec3::new(0.0, level, -0.6);
        let crate_mark = Mark::new(
            tracks::Kind::Box,
            place,
            Vec3::new(1.0, 0.0, 0.4),
            Vec2::splat(0.25),
            1.0,
        );
        renderer.marks.add(crate_mark);
        let place = Vec3::new(0.9, level, -0.5);
        let ball = Mark::new(tracks::Kind::Round, place, Vec3::X, Vec2::splat(0.2), 1.0);
        renderer.marks.add(ball);
        let pressed = look(&mut renderer, near);
        save_for_a_look(&pressed, "tracks");
        let change = flat.difference(&pressed);
        println!("marks change {change}");
        assert!(change > 1.0);

        // All of the map is made again after a long walk.
        look(&mut renderer, near + Vec3::new(70.0, 0.0, 0.0));
        let back = look(&mut renderer, near);
        println!("after a walk: {}", back.difference(&pressed));
        assert!(back.difference(&pressed) < 0.01);

        // The same from the edge of the map.
        let mut others = new(&document);
        others.marks = renderer.marks.clone();
        assert!(look(&mut others, near).difference(&pressed) < 0.01);

        if Live::is_possible(&gpu) {
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let paths = PathSettings {
                samples: 128,
                denoise: false,
                bounces: 0,
                ..PathSettings::default()
            };
            let mut frame = moment(near, "none+sun");
            frame.settings = frame.settings.path_traced();
            while live.samples().0 < paths.samples {
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            }
            let traced = canvas.read(&gpu).unwrap();
            save_for_a_look(&traced, "tracks-traced");
            let far = traced.difference(&pressed);
            println!("path traced: {far}, flat {}", traced.difference(&flat));
            assert!(far < traced.difference(&flat));
        }

        // All else that draws with the same shaders.
        let mut tree = Object::new(Shape::Tree);
        tree.position = Vec3::new(0.0, level, -30.0);
        document.objects.push(tree);
        let mut others = new(&document);
        let all = "none+sun+lod+culling+impostors+virtualizedgeometry+virtualtexturing";
        others.draw_settled(&canvas.view, &moment(near, all));
        canvas.read(&gpu).unwrap();

        // The game stopped.
        renderer.marks.clear();
        assert!(look(&mut renderer, near).difference(&flat) < 0.01);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn lamps_that_shine_one_way_look_path_traced() {
        for (name, kind) in [
            ("spot", LightType::Spot),
            ("rectangle", LightType::Rectangle),
        ] {
            let far = one_way_lamps(name, kind, "none+lights+clusters", false);
            assert!(far < 4.0, "{name}: {far}");
            let name = format!("{name}-shadow");
            let far = one_way_lamps(&name, kind, "none+lights+clusters+manylights", true);
            assert!(far < 5.0, "{name}: {far}");
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn many_lights_needs_lamps() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let canvas = Canvas::new(&gpu, SIZE);
        for has_lamps in [true, false] {
            let mut scene = crate::scenes::by_name("night").unwrap();
            if !has_lamps {
                scene.lights.clear();
            }
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let frame = Frame {
                settings: Settings::parse("none+sun+lights+manylights").unwrap(),
                ..frame(&renderer, 0.0)
            };
            for _ in 0..2 {
                renderer.draw(&canvas.view, &frame, None);
            }
            assert_eq!(renderer.targets.many_lights.is_some(), has_lamps);
            assert_eq!(renderer.shared.world.is_some(), has_lamps);
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn another_way_for_many_lamps_starts_again() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let canvas = Canvas::new(&gpu, SIZE);
        let mut scene = crate::scenes::by_name("night").unwrap();
        let lamps = scene.lights.clone();
        scene.lights = lamps.iter().cycle().take(600).cloned().collect();
        for lamp in &mut scene.lights {
            (lamp.range, lamp.motion) = (100.0, None);
            lamp.color *= 0.1;
        }
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let mut pictures = Vec::new();
        // Without clusters, pixels look at all lamps.
        for settings in ["none+lights+manylights", "none+lights+clusters+manylights"] {
            for _ in 0..24 {
                let frame = Frame {
                    settings: Settings::parse(settings).unwrap(),
                    ..frame(&renderer, 0.0)
                };
                renderer.draw(&canvas.view, &frame, None);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            }
            pictures.push(canvas.read(&gpu).unwrap());
        }
        let far = pictures[0].difference(&pictures[1]);
        println!("all lamps and chosen ones: {far}");
        assert!(renderer.was_crowded && far < 6.0);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn large_lamps_have_soft_shadows() {
        let change = |scene: &mut Scene| {
            for light in &mut scene.lights {
                light.size = 0.5;
            }
        };
        let soft = many_lights_from_path_tracer("large", [&change, &change], 64);
        let sharp = many_lights_from_path_tracer("small", [&|_| {}, &change], 64);
        assert!(
            soft < 10.0 && (soft == 0.0 || soft < 0.9 * sharp),
            "{soft} {sharp}"
        );
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn many_lamps_can_overlap() {
        let change = |scene: &mut Scene| {
            let lamps = scene.lights.clone();
            let mut random = crate::random::Random::new(5);
            scene.lights = (0..1000)
                .map(|index| {
                    let mut lamp = lamps[index % lamps.len()].clone();
                    lamp.position = Vec3::new(
                        random.between(-25.0, 25.0),
                        random.between(0.5, 9.0),
                        random.between(-25.0, 27.0),
                    );
                    lamp.color *= 0.15;
                    lamp
                })
                .collect();
            assert!(many_lights::is_crowded(&scene.lights, 0.0));
        };
        // Half of it is noise of the path tracer, and edges.
        assert!(many_lights_from_path_tracer("crowd", [&change, &change], 48) < 10.5);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn rays_to_lamps_follow_edits() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let library = Library::new();
        let canvas = Canvas::new(&gpu, SIZE);
        let new = |document: &Document| fresh(&gpu, &library, document, SIZE);
        let lit = |renderer: &mut Renderer| {
            renderer.number = 0;
            let frame = Frame {
                settings: Settings::parse("none+lights+clusters+manylights").unwrap(),
                ..frame(renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let mut documents = edits();
        documents.push(with_graph(Graph {
            blend: Blend::Masked,
            ..Graph::default()
        }));
        let mut edited = new(&documents[0]);
        lit(&mut edited);
        for (index, document) in documents.iter().enumerate().skip(1) {
            assert!(
                edited
                    .edit(library.scene(document, Moves::Game), 0.0)
                    .is_ok()
            );
            let difference = lit(&mut edited).difference(&lit(&mut new(document)));
            assert!(difference < 1.0, "edit {index}: {difference}");
        }
    }

    /// The pictures of the shapes in the assets, in assets/shapes. Run it again after a change to
    /// how a shape looks, with `MAXIMUS_TEST_PICTURES` as the folder for them, and see
    /// docs/checklists/testing.md for how to make them smaller.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn pictures_of_the_shapes() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let library = Library::new();
        let size = UVec2::new(1312, 864);
        for (name, shape) in crate::document::SHAPES {
            if crate::scenes::shape_picture(shape).is_none() {
                continue;
            }
            let mut document = Document::default();
            document.objects.retain(|object| object.shape.is_far());
            let sun = document.objects.iter_mut();
            for sun in sun.filter(|object| object.shape == Shape::Sun) {
                sun.set_sun(50.0, -20.0);
                sun.power *= 1.6;
            }
            let mut object = Object::new(shape);
            if object.color == Object::new(Shape::Cube).color {
                object.color = [0.5, 0.53, 0.57];
            }
            object.position = Vec3::ZERO;
            if shape == Shape::Lamp {
                object.power = 4.0;
            }
            // How much of it there is around its middle.
            let [low, high] = library.corners(&object);
            let (low, high) = (low * object.scale, high * object.scale);
            let (middle, mut radius) = ((low + high) / 2.0, (high - low).length() / 2.0);
            if shape == Shape::Lamp {
                radius = 0.1;
            }
            document.objects.push(object);
            let scene = library.scene(&document, Moves::Game);
            let mut renderer = Renderer::for_previews(&gpu, scene, picture::FORMAT, size);
            let canvas = Canvas::new(&gpu, size);
            let toward = Vec3::new(0.55, 0.45, 0.8).normalize();
            // Closer or further away until it fills the picture. A lamp is only a bright dot.
            let wanted = if shape == Shape::Lamp { 0.4 } else { 0.8 };
            let mut distance = radius * 2.3;
            let mut picture = None;
            for _ in 0..4 {
                let frame = Frame {
                    camera: Camera::new(middle + toward * distance, middle),
                    settings: Settings::parse("none+sun+sky+lights").unwrap(),
                    ..frame(&renderer, 0.0)
                };
                renderer.draw(&canvas.view, &frame, None);
                let drawn = canvas.read(&gpu).unwrap();
                distance *= drawn.filled() / wanted;
                picture = Some(drawn);
            }
            let picture = picture.expect("it was drawn");
            save_for_a_look(&picture, &name.to_lowercase());
        }
    }

    /// Where `MAXIMUS_TEST_PICTURES` says, if it does.
    fn save_for_a_look(picture: &Picture, name: &str) {
        if let Ok(dir) = std::env::var("MAXIMUS_TEST_PICTURES") {
            let file = std::path::Path::new(&dir).join(format!("{name}.png"));
            picture.save(&file).unwrap();
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_mirror_shows_what_the_path_tracer_shows() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 2;
        // A red ball on a floor like a mirror.
        let mut document = Document::default();
        document.objects[0].roughness = 0.03;
        document.objects[0].metallic = true;
        document.objects[0].color = [0.9; 3];
        document.objects[1].shape = Shape::Sphere;
        document.objects[1].color = [0.9, 0.05, 0.05];
        for (index, shape) in [Shape::Cube, Shape::Torus, Shape::Tree]
            .into_iter()
            .enumerate()
        {
            let mut object = Object::new(shape);
            object.position = Vec3::new(index as f32 * 2.0 - 2.0, 0.5, -1.5);
            object.color = [0.1, 0.3 + index as f32 * 0.1, 0.8];
            document.objects.push(object);
        }
        let scene = Library::new().scene(&document, Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let canvas = Canvas::new(&gpu, size);
        let lit = |renderer: &mut Renderer, settings: &str| {
            // The camera comes closer, so what was drawn before is somewhere else.
            for step in [3.0, 2.0, 1.0, 0.0] {
                let mut camera = (renderer.scene.path)(0.0);
                camera.position += Vec3::new(0.1, 0.05, 0.2) * step;
                let frame = Frame {
                    camera,
                    settings: Settings::parse(settings).unwrap(),
                    ..frame(renderer, 0.0)
                };
                renderer.draw(&canvas.view, &frame, None);
            }
            canvas.read(&gpu).unwrap()
        };
        let without = lit(&mut renderer, "none+sun+lights+sky");
        // A single picture has them too, and follows an edit at once.
        let single = |document: &Document, edited: Option<&Document>| {
            let library = Library::new();
            let scene = library.scene(document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            let frame = Frame {
                settings: Settings::parse("none+sun+lights+sky+reflections").unwrap(),
                ..frame(&renderer, 0.0)
            };
            let mut side = renderer.side(size, frame.settings);
            renderer.swap(&mut side);
            renderer.draw(&canvas.view, &frame, None);
            if let Some(edited) = edited {
                let edit = renderer.edit(library.scene(edited, Moves::Game), 0.0);
                assert!(edit.is_ok_and(|edit| edit == Edit::Kept));
                renderer.swap(&mut side);
                side.forget_history();
                renderer.swap(&mut side);
                renderer.draw(&canvas.view, &frame, None);
            }
            canvas.read(&gpu).unwrap()
        };
        assert!(single(&document, None).difference(&without) > 1.0);
        let mut green = document.clone();
        green.objects[1].color = [0.05, 0.9, 0.05];
        let expected = single(&green, None);
        assert!(single(&document, Some(&green)).difference(&expected) < 0.1);
        let with = lit(&mut renderer, "none+sun+lights+sky+reflections");
        assert!(with != without);
        let rays = "none+sun+lights+sky+reflections+rayreflections";
        let complete = lit(&mut renderer, rays);
        let bounced = lit(&mut renderer, &format!("{rays}+gi"));
        save_for_a_look(&bounced, "mirror-rays-gi");
        if Live::is_possible(&gpu) {
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let paths = PathSettings {
                samples: 64,
                denoise: false,
                ..PathSettings::default()
            };
            let expected = trace_with(&gpu, &mut renderer, &mut live, 0.0, paths);
            let far =
                [&without, &with, &complete, &bounced].map(|picture| picture.difference(&expected));
            save_for_a_look(&without, "mirror-without");
            save_for_a_look(&with, "mirror-with");
            save_for_a_look(&complete, "mirror-rays");
            save_for_a_look(&expected, "mirror-traced");
            let [nothing, picture, rays, bounced] = far;
            println!("from the path tracer: {nothing}, {picture}, rays {rays}, and gi {bounced}");
            assert!(rays < picture && picture < nothing);
        }
        // Without them, everything is as before.
        assert!(lit(&mut renderer, "none+sun+lights+sky") == without);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn bounced_light_follows_edits() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let library = Library::new();
        let new = |document: &Document| fresh(&gpu, &library, document, SIZE);
        // Enough frames to forget what was there before.
        let lit = |renderer: &mut Renderer| {
            let canvas = Canvas::new(&gpu, SIZE);
            for _ in 0..200 {
                renderer.draw(&canvas.view, &frame(renderer, 0.0), None);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .unwrap();
            }
            canvas.read(&gpu).unwrap()
        };
        let mut documents = edits();
        // A material made of nodes needs other shaders for following rays.
        let mut graph = Graph {
            blend: Blend::Masked,
            ..Graph::default()
        };
        let node = graph.add(Kind::VectorParameter, [0.0; 2]).unwrap();
        let color = Value::Color([0.8, 0.3, 0.1]);
        graph.set(node, "value", color).unwrap();
        graph.connect(node, "out", 1, "base_color").unwrap();
        documents.push(with_graph(graph));
        let mut edited = new(&documents[0]);
        lit(&mut edited);
        for (index, document) in documents.iter().enumerate().skip(1) {
            let Ok(_) = edited.edit(library.scene(document, Moves::Game), 0.0) else {
                panic!("edit {index} needed a new renderer");
            };
            let picture = lit(&mut edited);
            let difference = picture.difference(&lit(&mut new(document)));
            println!("edit {index}: {difference}");
            assert!(difference < 2.0, "edit {index}: {difference}");
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn shadows_are_not_black_where_probes_still_wait() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let library = Library::new();
        let canvas = Canvas::new(&gpu, SIZE);
        let block = |position: [f32; 3], scale: [f32; 3]| {
            let mut block = Object::new(Shape::Cube);
            (block.position, block.scale) = (position.into(), scale.into());
            block
        };
        let scene = |blocks: Vec<Object>| {
            let mut document = Document::default();
            let lighting = Lighting {
                sun_height: 25.0,
                sun_direction: 180.0,
                fog: 0.0,
                ..Lighting::default()
            };
            document.world = lighting.world();
            document.objects = lighting.objects().to_vec();
            document.objects.extend(blocks);
            fresh(&gpu, &library, &document, SIZE)
        };
        // How bright each pixel is, in so many frames from a camera that gets there at once.
        let arrive = |renderer: &mut Renderer, frames: u32, camera| -> Vec<Vec<u32>> {
            let settings = Settings::parse("none+sun+sky+shadows+gi+demandprobes").unwrap();
            let frame = Frame {
                camera,
                settings,
                ..frame(renderer, 0.0)
            };
            let mut draw = || {
                renderer.draw(&canvas.view, &frame, None);
                let picture = canvas.read(&gpu).unwrap();
                let pixels = picture.pixels().iter();
                pixels.map(|rgb| rgb.map(u32::from).iter().sum()).collect()
            };
            (0..frames).map(|_| draw()).collect()
        };

        // Far shades of thick blocks on thick ground. Most of the far probes are inside them.
        let mut blocks = vec![block([0.0, -100.0, 0.0], [6000.0, 200.0, 2000.0])];
        blocks.extend((-14..14).map(|i: i32| {
            let height = 80 + (i * 37 % 50) * 2;
            let position = [i * 200, 0, -130 + i * 23 % 40].map(|place| place as f32);
            block(position, [150.0, height as f32, 60.0])
        }));
        let mut renderer = scene(blocks);
        for stop in 0..6 {
            let x = stop as f32 * 400.0 - 1000.0;
            let eye = Vec3::new(x, 12.0, 60.0);
            let camera = Camera::new(eye, Vec3::new(x + 10.0, 5.0, -100.0));
            let pictures = arrive(&mut renderer, 40, camera);
            let end = &pictures[39];
            for (number, picture) in pictures.iter().enumerate() {
                let both = picture.iter().zip(end);
                let black = both.filter(|(now, end)| **end > 60 && **now < 6);
                let black = black.count() as f32 / end.len() as f32;
                assert!(black < 0.001, "stop {stop}, frame {number}: {black}");
            }
        }

        // The light of the sky that stands in for probes doesn't get into what others store. So a closed
        // room is dark from the start, and soon when the camera gets there from elsewhere.
        let room = vec![
            block([0.0, -5.0, 0.0], [12.0, 10.0, 12.0]),
            block([0.0, 5.0, 0.0], [12.0, 1.0, 12.0]),
            block([-6.0, 2.5, 0.0], [1.0, 6.0, 12.0]),
            block([6.0, 2.5, 0.0], [1.0, 6.0, 12.0]),
            block([0.0, 2.5, -6.0], [12.0, 6.0, 1.0]),
            block([0.0, 2.5, 6.0], [12.0, 6.0, 1.0]),
        ];
        let mut renderer = scene(room.clone());
        let camera = Camera::new(Vec3::new(0.0, 1.7, 0.0), Vec3::new(0.0, 0.0, -3.0));
        let bright = |picture: &Vec<u32>| picture.iter().sum::<u32>() as f32 / picture.len() as f32;
        let light = bright(&arrive(&mut renderer, 1, camera)[0]);
        assert!(light < 3.0, "{light}");
        let away = Camera::new(Vec3::new(500.0, 1.7, 0.0), Vec3::new(500.0, 0.0, -3.0));
        let mut renderer = scene(room);
        arrive(&mut renderer, 3, away);
        let light: Vec<_> = arrive(&mut renderer, 40, camera)
            .iter()
            .map(bright)
            .collect();
        println!("closed room: {light:?}");
        assert!(light[39] < 10.0, "{light:?}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn probes_lit_by_demand_end_at_the_same_light() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let size = UVec2::new(320, 180);
        let library = Library::new();
        let new = |document: &Document| fresh(&gpu, &library, document, size);
        let lit = |renderer: &mut Renderer, by_demand: bool, frames: u32| {
            let canvas = Canvas::new(&gpu, size);
            let mut frame = frame(renderer, 0.0);
            frame.settings.switch("demandprobes", by_demand);
            // At edges it keeps a little of what was there before, for longer than this.
            frame.settings.switch("upscaling", false);
            for _ in 0..frames {
                renderer.draw(&canvas.view, &frame, None);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            }
            canvas.read(&gpu).unwrap()
        };
        let document = Document::default();
        let mut other = document.clone();
        other.objects[0].color = [0.9, 0.1, 0.05];
        let mut renderer = new(&document);
        let before = lit(&mut renderer, true, 100);
        let expected = lit(&mut new(&document), false, 100);
        let difference = before.difference(&expected);
        println!("the same scene: {difference}");
        assert!(difference < 1.0, "{difference}");
        // Follows an edit, and forgets what was there before.
        let edit = renderer.edit(library.scene(&other, Moves::Game), 0.0);
        assert!(edit.is_ok());
        let expected = lit(&mut new(&other), false, 100);
        assert!(before.difference(&expected) > 2.0);
        for (by_demand, frames) in [(true, 60), (false, 30), (true, 30)] {
            // The others go on with what the probes know.
            let difference = lit(&mut renderer, by_demand, frames).difference(&expected);
            println!("after an edit, by demand {by_demand}: {difference}");
            assert!(difference < 1.0, "{difference}");
        }
    }

    fn trace(gpu: &Gpu, renderer: &mut Renderer, live: &mut Live, time: f32) -> Picture {
        let paths = PathSettings {
            samples: 2,
            // It would also show what was there before.
            denoise: false,
            ..PathSettings::default()
        };
        trace_with(gpu, renderer, live, time, paths)
    }

    fn trace_with(
        gpu: &Gpu,
        renderer: &mut Renderer,
        live: &mut Live,
        time: f32,
        paths: PathSettings,
    ) -> Picture {
        renderer.number = 0;
        let canvas = Canvas::new(gpu, renderer.output_size);
        let frame = frame(renderer, time);
        for _ in 0..10_000 {
            live.draw(gpu, renderer, &canvas.view, &frame, paths);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            if live.samples().0 == paths.samples {
                return canvas.read(gpu).unwrap();
            }
        }
        panic!("the picture was never finished");
    }

    fn frame(renderer: &Renderer, time: f32) -> Frame {
        Frame {
            camera: (renderer.scene.path)(0.0),
            time,
            settings: Settings::parse("high").unwrap(),
            grid: false,
        }
    }

    /// A scene whose cube has the material.
    fn with_graph(graph: Graph) -> Document {
        let mut document = Document::default();
        let source = Source::Nodes { graph, draft: None };
        let name = String::new();
        let material = MaterialAsset {
            id: 1,
            name,
            source,
            folder: None,
            shared: false,
        };
        document.materials.push(Arc::new(material));
        document.objects[1].material = Some(1);
        document
    }

    /// Different numbers of objects, lamps, materials and meshes in use, one after the other.
    fn edits() -> Vec<Document> {
        let mut documents = vec![Document::default()];
        let mut edit = |change: &dyn Fn(&mut Document)| {
            let mut document = documents.last().unwrap().clone();
            change(&mut document);
            documents.push(document);
        };
        edit(&|document| {
            for (index, (_, shape)) in SHAPES.into_iter().enumerate() {
                let mut object = Object::new(shape);
                object.position = Vec3::new(index as f32 * 0.5 - 2.0, 0.5, -1.0);
                if shape == Shape::Terrain {
                    // Otherwise it would hide the others.
                    object.position.y = -300.0;
                }
                document.objects.push(object);
            }
        });
        // More than fit in the first 32 bits of a cluster.
        edit(&|document| {
            for index in 0..40 {
                let mut lamp = Object::new(Shape::Lamp);
                lamp.position = Vec3::new(index as f32 * 0.1 - 2.0, 1.0, 1.0);
                lamp.power = 0.2;
                document.objects.push(lamp);
            }
        });
        edit(&|document| drop(document.objects.remove(1)));
        // As many objects as before, but one has another mesh.
        edit(&|document| document.objects[1].shape = Shape::Torus);
        // A mesh of its own, which changes and goes away again.
        let solid = Library::new().solid(Shape::Cube).unwrap();
        for amount in [0.5, 1.0] {
            let longer = SharedSolid::new(solid.extrude(&[2].into()).unwrap().at(amount));
            edit(&|document| document.objects[1].mesh = Some(longer.clone()));
        }
        edit(&|document| document.objects[1].mesh = None);
        // The ground still has light, so that it can be seen to go.
        edit(&|document| {
            let mut index = 0;
            document.objects.retain(|object| {
                index += 1;
                index == 1 || matches!(object.shape, Shape::Sun | Shape::Sky)
            });
        });
        edit(&|document| document.objects.clear());
        // Without a light, only what glows can be seen.
        edit(&|document| {
            document.objects.push(Object {
                glow: 1.0,
                ..Object::new(Shape::Cube)
            });
        });
        documents
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn an_hdri_lights_the_scene() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let mut library = Library::new();
        // Red above and blue below.
        let file = std::env::temp_dir().join(format!("maximus-hdri-{}.hdr", std::process::id()));
        let image = image::Rgb32FImage::from_fn(64, 32, |_, y| {
            image::Rgb(if y < 16 {
                [0.8, 0.0, 0.0]
            } else {
                [0.0, 0.0, 0.8]
            })
        });
        image.save(&file).unwrap();
        library.load_environment(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let with_sky = |change: &dyn Fn(&mut SkySettings)| {
            let mut document = Document::default();
            let sky = document.objects.iter_mut().find_map(|o| o.sky.as_mut());
            change(sky.unwrap());
            document
        };
        let hdri = with_sky(&|sky| {
            (sky.source, sky.file) = (SkySource::Hdri, Some(file.clone()));
        });
        let new = |document: &Document| fresh(&gpu, &library, document, SIZE);
        let picture = |renderer: &mut Renderer| {
            renderer.number = 0;
            let canvas = Canvas::new(&gpu, SIZE);
            let mut frame = frame(renderer, 0.0);
            // Upscaling starts with a black frame on a Mac. Probes remember the light from before
            // an edit for a while, which `bounced_light_follows_edits` is about.
            frame.settings = Settings::parse("high-upscaling-gi").unwrap();
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        let gray = picture(&mut new(&Document::default()));
        let expected = picture(&mut new(&hdri));
        assert!(expected.difference(&gray) > 10.0);
        let mut edited = new(&Document::default());
        picture(&mut edited);
        assert!(edited.edit(library.scene(&hdri, Moves::Game), 0.0).is_ok());
        assert!(picture(&mut edited).difference(&expected) < 0.1);
        // Without the background, only the light stays.
        let mut unseen = hdri.clone();
        let sky = unseen.objects.iter_mut().find_map(|o| o.sky.as_mut());
        sky.unwrap().background = false;
        let unseen = picture(&mut new(&unseen));
        assert!(unseen.difference(&expected) > 5.0 && unseen.difference(&gray) > 5.0);
        // And path traced.
        if Live::is_possible(&gpu) {
            let traced = |document: &Document| {
                let mut renderer = new(document);
                let mut live = Live::new(&gpu, &renderer).unwrap();
                trace(&gpu, &mut renderer, &mut live, 0.0)
            };
            assert!(traced(&hdri).difference(&traced(&Document::default())) > 10.0);
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn images_stay_where_they_are_when_a_cube_is_modelled() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let library = Library::new();
        // The color shows the place on the image.
        let mut graph = Graph::default();
        let place = graph.add(Kind::TextureCoordinate, [0.0; 2]).unwrap();
        let blue = graph.add(Kind::Constant, [0.0; 2]).unwrap();
        let color = graph.add(Kind::Append, [0.0; 2]).unwrap();
        graph.connect(place, "out", color, "a").unwrap();
        graph.connect(blue, "out", color, "b").unwrap();
        graph.connect(color, "out", 1, "base_color").unwrap();
        let mut plain = with_graph(graph);
        plain.objects[1].scale = Vec3::new(1.5, 1.0, 0.7);
        let mut modelled = plain.clone();
        let cube = library.solid(Shape::Cube).unwrap();
        modelled.objects[1].mesh = Some(SharedSolid::new(cube));
        let [expected, found] = [plain, modelled].map(|document| {
            let scene = library.scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            draw(&gpu, &mut renderer, 0.0)
        });
        assert!(found.largest_difference(&expected) <= 2);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn simpler_meshes_cast_no_shadows_on_themselves() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = UVec2::new(640, 360);
        let mut document = Document::default();
        // Far enough apart that none is in the shadow of another.
        document.objects = (0..8)
            .map(|index| {
                let mut ball = Object::new(Shape::Sphere);
                let far = index as f32 * 5.0;
                ball.position = Vec3::new(far * 0.7 - 4.0, 0.0, -far);
                ball
            })
            .collect();
        let scene = Library::new().scene(&document, Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let mut draw = |settings: &str| {
            renderer.number = 0;
            let canvas = Canvas::new(&gpu, size);
            let frame = Frame {
                camera: Camera::new(Vec3::new(0.0, 2.0, 9.0), Vec3::new(4.0, 0.0, -10.0)),
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        let lit = draw("none+sun+lod");
        let shadowed = draw("none+sun+lod+shadows");
        assert_eq!(shadowed.darker_parts(&lit, 25), 0);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn an_edited_scene_looks_like_a_new_one() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let mut library = Library::new();
        let file = crate::model::tests::write_square("edits", [0, 1, 2, 0, 2, 3]);
        let (models, _) = library.import(&file).unwrap();
        let image = file.with_file_name("a.png");
        library.load_image(&image).unwrap();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let library = library;
        let new = |document: &Document| fresh(&gpu, &library, document, SIZE);
        let mut documents = edits();
        // A model with an image and holes, then without the cube next to it.
        let mut with_model = Document::default();
        for mut model in models {
            model.position = Vec3::new(1.5, 1.0, 0.0);
            with_model.objects.push(model);
        }
        documents.push(with_model.clone());
        with_model.objects.remove(1);
        documents.push(with_model.clone());
        // Materials with nodes: without an image, then with one, holes and light of its own.
        documents.push(with_graph(Graph::default()));
        let mut with_nodes = with_graph(everything(1));
        let name = String::new();
        let image = ImageAsset {
            id: 1,
            name,
            file: image,
            folder: None,
        };
        with_nodes.images.push(Arc::new(image));
        // The same mesh with holes, without them, and with the holes of the model filled.
        with_nodes.objects.push(Object::new(Shape::Cube));
        documents.push(with_nodes.clone());
        let mut solid = with_graph(Graph::default());
        let mut model = with_model.objects.pop().unwrap();
        documents.push(solid.clone());
        model.material = Some(1);
        solid.objects.push(model);
        documents.push(solid);
        documents.push(with_nodes);
        let mut edited = new(&documents[0]);
        let mut live = Live::is_possible(&gpu).then(|| Live::new(&gpu, &edited).unwrap());
        let mut last = draw(&gpu, &mut edited, 0.0);
        for (index, document) in documents.iter().enumerate().skip(1) {
            let Ok(edit) = edited.edit(library.scene(document, Moves::Game), 0.0) else {
                panic!("edit {index} needed a new renderer");
            };
            assert!(edit != Edit::Kept);
            let mut fresh = new(document);
            if let Some(live) = &mut live {
                live.scene_changed(&gpu, &edited, edit);
                let mut fresh_live = Live::new(&gpu, &fresh).unwrap();
                let expected = trace(&gpu, &mut fresh, &mut fresh_live, 0.0);
                assert!(
                    trace(&gpu, &mut edited, live, 0.0) == expected,
                    "path traced edit {index}"
                );
            }
            let picture = draw(&gpu, &mut edited, 0.0);
            assert!(picture == draw(&gpu, &mut fresh, 0.0), "edit {index}");
            assert!(picture != last, "edit {index} changed nothing");
            last = picture;
        }
        // Another library has meshes of its own.
        let other = Library::new().scene(&documents[0], Moves::Game);
        assert!(edited.edit(other, 0.0).is_err());
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_stroke_on_terrain_looks_like_a_new_scene() {
        use crate::{
            sculpt::{Stroke, Tool},
            terrain::{SharedTerrain, Terrain},
        };
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let library = Library::new();
        let ground = SharedTerrain::from(Terrain {
            size: 100.0,
            height: 15.0,
            ..Terrain::default()
        });
        let with = |ground: &SharedTerrain| {
            let mut document = Document::default();
            let mut object = Object::new(Shape::Terrain);
            object.position.y = -2.0;
            object.terrain = Some(ground.clone());
            document.objects.push(object);
            document
        };
        let stroke = Stroke {
            tool: Tool::Raise,
            path: vec![Vec3::ZERO],
            radius: 12.0,
            softness: 0.8,
            amount: 3.0,
            seed: 0,
        };
        let (quick, changed) = ground.sculpt(&[stroke], true).unwrap();
        let first = with(&ground);
        let mut edited = fresh(&gpu, &library, &first, SIZE);
        let mut last = draw(&gpu, &mut edited, 0.0);
        for shaped in [&quick, &quick.finished(changed), &ground] {
            let document = with(shaped);
            let edit = edited.edit(library.scene(&document, Moves::Game), 0.0);
            assert!(edit.is_ok_and(|edit| edit == Edit::ReplacedMeshes));
            let picture = draw(&gpu, &mut edited, 0.0);
            let mut new = fresh(&gpu, &library, &document, SIZE);
            assert!(picture == draw(&gpu, &mut new, 0.0));
            assert!(picture != last);
            last = picture;
        }
    }

    /// Everything in it is warm: wood, plaster and a red rug. Its surfaces were green on a Mac.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_house_has_warm_colors() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let file = std::path::Path::new("assets/templates/architecture.json");
        let document = Document::open(file).unwrap();
        let mut library = Library::new();
        library.load_with_steps(&document, &[]);
        let size = UVec2::new(640, 400);
        let scene = library.scene(&document, Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let canvas = Canvas::new(&gpu, size);
        let mut wrong = Vec::new();
        for (name, settings) in [
            ("plain", "none+sun+sky+lights+culling+shadows"),
            (
                "virtual",
                "none+sun+sky+lights+culling+shadows+virtualtexturing",
            ),
            (
                "bounced",
                "none+sun+sky+lights+culling+shadows+gi+virtualtexturing",
            ),
            (
                "manylights",
                "none+sun+sky+lights+culling+shadows+manylights",
            ),
        ] {
            let mut frame = Frame {
                camera: document.view.as_ref().unwrap().camera(),
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            if !World::is_possible(&gpu.device) {
                frame.settings.switch("gi", false);
            }
            renderer.draw_settled(&canvas.view, &frame);
            let picture = canvas.read(&gpu).unwrap();
            save_for_a_look(&picture, &format!("house-{name}"));
            let pixels = picture.pixels();
            let sum: Vec3 = pixels.iter().map(|at| Vec3::from(at.map(f32::from))).sum();
            let color = sum / pixels.len() as f32;
            println!("{name}: {color}");
            if color.x < color.y || color.y < color.z {
                wrong.push(name);
            }
        }
        assert_eq!(wrong, Vec::<&str>::new());
    }

    /// However many images a material has. On a Mac, the red of such a ground was lost with tiles.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn grounds_of_many_images_keep_their_red() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = UVec2::new(640, 360);
        let canvas = Canvas::new(&gpu, size);
        let mut library = Library::new();
        // Two reddish colors, two images of bumps and two of plain numbers, all larger than a tile.
        let images = [
            [200, 120, 60],
            [128, 128, 255],
            [230, 170, 140],
            [128, 128, 255],
            [180, 180, 180],
            [90, 90, 90],
        ];
        let mut document = Document::default();
        for (index, color) in images.into_iter().enumerate() {
            let name = format!("maximus-ground-{}-{index}.png", std::process::id());
            let file = std::env::temp_dir().join(name);
            let image = image::RgbImage::from_fn(1024, 1024, |x, y| {
                let fine = ((x / 8 + y / 8) % 2) as u8 * 20;
                image::Rgb(color.map(|part: u8| part.saturating_sub(fine)))
            });
            image.save(&file).unwrap();
            library.load_image(&file).unwrap();
            std::fs::remove_file(&file).unwrap();
            document.images.push(Arc::new(ImageAsset {
                id: index as u32 + 1,
                name: format!("{index}"),
                file,
                folder: None,
            }));
        }
        let world = |graph: &mut Graph, image: usize, read_as: &str| {
            let node = graph.add(Kind::WorldAlignedTexture, [0.0; 2]).unwrap();
            let image = Value::Number(image as f32);
            graph.set(node, "image", image).unwrap();
            graph
                .set(node, "read_as", Value::Text(read_as.into()))
                .unwrap();
            node
        };
        let mut two = Graph::default();
        let color = world(&mut two, 1, "Color");
        let bumps = world(&mut two, 2, "Normal");
        two.connect(color, "rgb", 1, "base_color").unwrap();
        two.connect(bumps, "rgb", 1, "normal").unwrap();
        // Cobblestone with snow in between, and then more of both on top.
        let mixed = |layers: usize| {
            let mut graph = Graph::default();
            let [rough, mask] = [5, 6].map(|image| world(&mut graph, image, "Linear"));
            graph.connect(rough, "g", 1, "roughness").unwrap();
            for (first, read_as, input) in [(1, "Color", "base_color"), (2, "Normal", "normal")] {
                let mut below = (world(&mut graph, first, read_as), "rgb");
                for layer in 1..layers {
                    let above = world(&mut graph, first + layer % 2 * 2, read_as);
                    let mix = graph.add(Kind::Lerp, [0.0; 2]).unwrap();
                    graph.connect(below.0, below.1, mix, "a").unwrap();
                    graph.connect(above, "rgb", mix, "b").unwrap();
                    graph.connect(mask, "r", mix, "alpha").unwrap();
                    below = (mix, "out");
                }
                graph.connect(below.0, below.1, 1, input).unwrap();
            }
            graph
        };
        let [six, twelve] = [2, 5].map(mixed);

        let camera = Camera::new(Vec3::new(1.5, 1.2, 3.0), Vec3::new(0.0, 0.3, 0.0));
        let mut wrong = Vec::new();
        // All materials of a scene are in one shader.
        for (name, graphs) in [
            ("two", vec![&two]),
            ("six", vec![&six]),
            ("twelve", vec![&twelve]),
            ("all", vec![&two, &six, &twelve]),
        ] {
            let images = document.images.clone();
            let mut document = with_graph(graphs[0].clone());
            document.images = images;
            document.objects[0].material = Some(1);
            for (id, graph) in (2..).zip(&graphs[1..]) {
                let source = Source::Nodes {
                    graph: (*graph).clone(),
                    draft: None,
                };
                let material = (*document.materials[0]).clone();
                let material = MaterialAsset {
                    id,
                    source,
                    ..material
                };
                document.materials.push(Arc::new(material));
                document.objects[1].material = Some(id);
            }
            let mut renderer = fresh(&gpu, &library, &document, size);
            for plain in ["none+sun+sky+shadows", "none+sun+sky+shadows+gi+gtao"] {
                let [whole, tiled] = ["", "+virtualtexturing"].map(|tiles| {
                    let settings = format!("{plain}{tiles}");
                    let mut frame = Frame {
                        camera,
                        settings: Settings::parse(&settings).unwrap(),
                        ..frame(&renderer, 0.0)
                    };
                    if !World::is_possible(&gpu.device) {
                        frame.settings.switch("gi", false);
                    }
                    renderer.previous = None;
                    renderer.draw_settled(&canvas.view, &frame);
                    let picture = canvas.read(&gpu).unwrap();
                    save_for_a_look(&picture, &format!("ground-{name}-{settings}"));
                    picture
                });
                let [red, tiled_red] = [&whole, &tiled].map(|picture| {
                    let pixels = picture.pixels();
                    pixels.iter().map(|at| f32::from(at[0])).sum::<f32>() / pixels.len() as f32
                });
                let difference = tiled.difference(&whole);
                println!("{name}, {plain}: red {red}, with tiles {tiled_red}, {difference} apart");
                if (tiled_red - red).abs() > 2.0 || difference > 2.0 {
                    wrong.push(format!("{name}, {plain}"));
                }
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }

    /// Nodes that only say what a plain object can say, too.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn nodes_look_like_the_same_plain_material() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let library = Library::new();
        let color = [0.8, 0.3, 0.1];
        let mut graph = Graph::default();
        let node = graph.add(Kind::VectorParameter, [0.0; 2]).unwrap();
        graph.set(node, "value", Value::Color(color)).unwrap();
        graph.connect(node, "out", 1, "base_color").unwrap();
        graph.set(1, "roughness", Value::Number(0.3)).unwrap();
        graph.set(1, "metallic", Value::Number(1.0)).unwrap();
        let mut plain = Document::default();
        plain.objects[1] = Object {
            color,
            roughness: 0.3,
            metallic: true,
            ..plain.objects[1].clone()
        };
        // It cuts nothing out, but is drawn as if it could.
        let masked = Graph {
            blend: Blend::Masked,
            ..graph.clone()
        };
        let [mut plain, mut nodes, mut masked] = [plain, with_graph(graph), with_graph(masked)]
            .map(|document| {
                let scene = library.scene(&document, Moves::Game);
                Renderer::new(&gpu, scene, picture::FORMAT, SIZE)
            });
        let expected = draw(&gpu, &mut plain, 0.0);
        for renderer in [&mut nodes, &mut masked] {
            let found = draw(&gpu, renderer, 0.0);
            assert!(found.largest_difference(&expected) <= 2);
        }
        if Live::is_possible(&gpu) {
            let traced = |renderer: &mut Renderer| {
                let mut live = Live::new(&gpu, renderer).unwrap();
                trace(&gpu, renderer, &mut live, 0.0)
            };
            let expected = traced(&mut plain);
            for renderer in [&mut nodes, &mut masked] {
                assert!(traced(renderer).largest_difference(&expected) <= 2);
            }
        }
    }

    /// See apart.rs.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn materials_worked_out_later_look_the_same() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let mut library = Library::new();
        let file = std::env::temp_dir().join(format!("maximus-later-{}.png", std::process::id()));
        let bumps = image::RgbImage::from_fn(64, 64, |x, y| {
            let steep =
                |at: u32| (128.0 + 90.0 * (at as f32 * std::f32::consts::TAU / 32.0).sin()) as u8;
            image::Rgb([steep(x), steep(y), 220])
        });
        bumps.save(&file).unwrap();
        library.load_image(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let mut graph = Graph::default();
        let noise = graph.add(Kind::Noise, [0.0; 2]).unwrap();
        graph.set(noise, "scale", Value::Number(1.5)).unwrap();
        graph.connect(noise, "out", 1, "base_color").unwrap();
        let bump = graph.add(Kind::WorldAlignedTexture, [0.0; 2]).unwrap();
        graph.set(bump, "image", Value::Number(1.0)).unwrap();
        graph.set(bump, "size", Value::Number(0.7)).unwrap();
        graph
            .set(bump, "read_as", Value::Text("Normal".into()))
            .unwrap();
        graph.connect(bump, "rgb", 1, "normal").unwrap();
        let mut document = with_graph(graph);
        document.images.push(Arc::new(ImageAsset {
            id: 1,
            name: "bumps".into(),
            file,
            folder: None,
        }));
        // Something else is in front of it.
        let mut other = Object::new(Shape::Sphere);
        other.position = Vec3::new(0.4, 0.5, 1.0);
        other.scale = Vec3::splat(0.5);
        document.objects.push(other);
        // Seen from the side, far away.
        document.objects[1].scale = Vec3::new(40.0, 0.5, 40.0);
        let scene = library.scene(&document, Moves::Game);
        let canvas = Canvas::new(&gpu, SIZE * 2);
        for settings in [
            "none+sun+sky+shadows",
            "none+sun+sky+lod+culling+occlusion+impostors+gtao",
            "none+sun+sky+upscaling+scale67",
        ] {
            let [later, usual] = [true, false].map(|apart| {
                // Both start with the same one of the places that upscaling takes turns with.
                let mut renderer = Renderer::new(&gpu, scene.clone(), picture::FORMAT, SIZE * 2);
                renderer.savings.apart = apart;
                let frame = Frame {
                    settings: Settings::parse(settings).unwrap(),
                    ..frame(&renderer, 0.0)
                };
                renderer.draw_settled(&canvas.view, &frame);
                assert_eq!(renderer.apart_bindings.is_some(), apart);
                canvas.read(&gpu).unwrap()
            });
            save_for_a_look(&later, "materials-later");
            save_for_a_look(&usual, "materials-as-usual");
            let difference = later.difference(&usual);
            println!("{settings}: {difference}");
            assert!(difference < 0.3, "{difference}");
        }
    }

    /// Far away, an image that grows is 64 times as large.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn an_image_that_grows_looks_like_a_larger_one_far_away() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let mut library = Library::new();
        let file = std::env::temp_dir().join(format!("maximus-grows-{}.png", std::process::id()));
        let spots = image::RgbImage::from_fn(128, 128, |x, y| {
            image::Rgb([
                (x * 2) as u8,
                (y * 2) as u8,
                if x / 32 == y / 32 { 255 } else { 0 },
            ])
        });
        spots.save(&file).unwrap();
        library.load_image(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let new = |size: f32, grows_from: f32| {
            let mut graph = Graph::default();
            let node = graph.add(Kind::WorldAlignedTexture, [0.0; 2]).unwrap();
            for (setting, value) in [("image", 1.0), ("size", size), ("grows_from", grows_from)] {
                graph.set(node, setting, Value::Number(value)).unwrap();
            }
            graph.connect(node, "rgb", 1, "base_color").unwrap();
            let mut document = with_graph(graph);
            document.images.push(Arc::new(ImageAsset {
                id: 1,
                name: "spots".into(),
                file: file.clone(),
                folder: None,
            }));
            let scene = library.scene(&document, Moves::Game);
            Renderer::new(&gpu, scene, picture::FORMAT, SIZE)
        };
        let (mut large, mut small) = (new(0.64, 0.0), new(0.01, 0.0));
        let (mut grown, mut later) = (new(0.01, 0.001), new(0.01, 1000.0));
        let expected = draw(&gpu, &mut large, 0.0);
        assert!(draw(&gpu, &mut grown, 0.0).largest_difference(&expected) <= 2);
        let expected = draw(&gpu, &mut small, 0.0);
        assert!(draw(&gpu, &mut later, 0.0).largest_difference(&expected) <= 2);
        assert!(draw(&gpu, &mut grown, 0.0).largest_difference(&expected) > 20);
        if Live::is_possible(&gpu) {
            let traced = |renderer: &mut Renderer| {
                let mut live = Live::new(&gpu, renderer).unwrap();
                trace(&gpu, renderer, &mut live, 0.0)
            };
            let expected = traced(&mut large);
            assert!(traced(&mut grown).largest_difference(&expected) <= 2);
        }
    }

    /// Everything that the Material node can do, on a ball each: how the balls look in Realtime, also
    /// with shadows for every lamp, and path traced, with two methods.
    fn shaded_balls(gpu: &Gpu, graphs: &[(&str, Graph)], samples: u32) -> [Picture; 4] {
        const ACROSS: usize = 4;
        let mut document = Document::default();
        document.objects.remove(1);
        document.world.fog = 0.0;
        for (index, (name, graph)) in graphs.iter().enumerate() {
            let source = Source::Nodes {
                graph: graph.clone(),
                draft: None,
            };
            let material = document.add_material(name, source);
            let mut ball = Object::new(Shape::Sphere);
            ball.scale = Vec3::splat(0.2);
            let (column, row) = (index % ACROSS, index / ACROSS);
            ball.position = Vec3::new(column as f32 * 0.5 - 0.75, 1.3 - row as f32 * 0.5, 0.0);
            ball.material = Some(material);
            document.objects.push(ball);
        }
        let camera = Camera::new(Vec3::new(0.0, 1.05, 2.0), Vec3::new(0.0, 1.05, 0.0));
        let scene = Library::new().scene(&document, Moves::Game);
        let size = UVec2::new(640, 480);
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, size);
        let canvas = Canvas::new(gpu, size);
        let settings = "none+sun+sky+lights+culling+shadows+gtao+gi+subsurface";
        let mut frame = Frame {
            camera,
            settings: Settings::parse(settings).unwrap(),
            ..frame(&renderer, 0.0)
        };
        if !World::is_possible(&gpu.device) {
            frame.settings.switch("gi", false);
        }
        renderer.draw_settled(&canvas.view, &frame);
        let realtime = canvas.read(gpu).unwrap();
        frame.settings.switch("manylights", true);
        renderer.draw_settled(&canvas.view, &frame);
        let many = canvas.read(gpu).unwrap();
        let traced = [Method::BruteForce, Method::Restir].map(|method| {
            let mut live = Live::new(gpu, &renderer).unwrap();
            let paths = PathSettings {
                method,
                samples,
                denoise: false,
                denoise_static: false,
                ..PathSettings::default()
            };
            for _ in 0..10_000 {
                live.draw(gpu, &mut renderer, &canvas.view, &frame, paths);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                if live.samples().0 == samples {
                    break;
                }
            }
            canvas.read(gpu).unwrap()
        });
        let [brute, restir] = traced;
        [realtime, many, brute, restir]
    }

    /// The average color of each ball in `shaded_balls`, from 0 to 255.
    fn balls(picture: &Picture, count: usize) -> Vec<Vec3> {
        let pixels = picture.pixels();
        // How many pixels a meter has where they are.
        let camera = Camera::new(Vec3::Z * 2.0, Vec3::ZERO);
        let scale = 240.0 / (camera.slopes(4.0 / 3.0).y * 2.0);
        let average = |index: usize| {
            // As far as the camera above sees them.
            let place = vec2(
                (index % 4) as f32 * 0.5 - 0.75,
                0.25 - (index / 4) as f32 * 0.5,
            );
            let middle = vec2(320.0, 240.0) + place * vec2(scale, -scale);
            let radius = (0.2 * scale * 0.9) as i32;
            let mut sum = Vec3::ZERO;
            let mut count = 0.0;
            for y in -radius..=radius {
                for x in -radius..=radius {
                    if x * x + y * y <= radius * radius {
                        let (x, y) = (middle.x as i32 + x, middle.y as i32 + y);
                        let color = pixels[(y * 640 + x) as usize];
                        sum += Vec3::from(color.map(f32::from));
                        count += 1.0;
                    }
                }
            }
            sum / count
        };
        (0..count).map(average).collect()
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn every_shading_looks_alike_in_realtime_and_path_traced() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let graph = |shading, settings: &[(&str, Value)]| {
            let mut graph = Graph::default();
            graph.shade(shading);
            // As far as light can get, because the balls are large.
            graph.subsurface *= 5.0;
            for (name, value) in settings {
                graph.set(1, name, value.clone()).unwrap();
            }
            graph
        };
        let (number, color) = (Value::Number, Value::Color);
        let red = || ("base_color", color([0.5, 0.05, 0.03]));
        let metal = || ("metallic", number(1.0));
        use Shading::{ClearCoat, Cloth, DefaultLit, Foliage, Hair, Subsurface, Unlit};
        let graphs = [
            ("plain", graph(DefaultLit, &[red()])),
            (
                "occluded",
                graph(DefaultLit, &[red(), ("ambient_occlusion", number(0.2))]),
            ),
            (
                "shiny",
                graph(
                    DefaultLit,
                    &[red(), ("specular", number(1.0)), ("roughness", number(0.2))],
                ),
            ),
            (
                "brushed",
                graph(
                    DefaultLit,
                    &[
                        metal(),
                        ("roughness", number(0.45)),
                        ("anisotropy", number(0.9)),
                    ],
                ),
            ),
            (
                "skin",
                graph(Subsurface, &[("base_color", color([0.75, 0.47, 0.36]))]),
            ),
            (
                "leaf",
                graph(Foliage, &[("subsurface_color", color([1.0, 1.0, 0.1]))]),
            ),
            (
                "varnished",
                graph(
                    ClearCoat,
                    &[red(), metal(), ("clear_coat_roughness", number(0.05))],
                ),
            ),
            (
                "velvet",
                graph(
                    Cloth,
                    &[
                        red(),
                        ("fuzz_color", color([0.9, 0.5, 0.4])),
                        ("roughness", number(0.7)),
                    ],
                ),
            ),
            (
                "brown hair",
                graph(
                    Hair,
                    &[
                        ("base_color", color([0.2, 0.09, 0.04])),
                        ("roughness", number(0.4)),
                    ],
                ),
            ),
            (
                "fair hair",
                graph(
                    Hair,
                    &[
                        ("base_color", color([0.7, 0.5, 0.25])),
                        ("roughness", number(0.3)),
                    ],
                ),
            ),
            (
                "unlit",
                graph(Unlit, &[("emissive_color", color([0.2, 0.5, 0.9]))]),
            ),
        ];
        let samples = if gpu.is_software() { 64 } else { 512 };
        let [realtime, many, traced, restir] = shaded_balls(&gpu, &graphs, samples);
        save_for_a_look(&realtime, "shading-realtime");
        save_for_a_look(&traced, "shading-traced");
        save_for_a_look(&restir, "shading-restir");
        save_for_a_look(&many, "shading-many");
        for (name, other, same, limit) in [
            ("ReSTIR", &restir, &traced, 5.0),
            ("shadows for every lamp", &many, &realtime, 14.0),
        ] {
            let pairs = balls(other, graphs.len()).into_iter();
            for ((ball, _), (a, b)) in graphs.iter().zip(pairs.zip(balls(same, graphs.len()))) {
                println!("{ball} with {name}: {a:.1}, without {b:.1}");
                assert!((a - b).abs().max_element() < limit, "{ball} with {name}");
            }
        }
        let (found, expected) = (balls(&realtime, graphs.len()), balls(&traced, graphs.len()));
        for ((name, _), (found, expected)) in graphs.iter().zip(found.iter().zip(&expected)) {
            println!("{name}: {found:.1} in realtime, {expected:.1} path traced");
        }
        for ((name, _), (found, expected)) in graphs.iter().zip(found.iter().zip(&expected)) {
            let far = (*found - *expected).abs().max_element();
            // Fair hair is the farthest off, by about 14.
            assert!(
                far < 15.0,
                "{name}: {found} in realtime, {expected} path traced"
            );
            assert!(
                *name == "plain" || (*found - balls(&realtime, 1)[0]).length() > 4.0,
                "{name}"
            );
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn glass_looks_alike_in_realtime_and_path_traced() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let graph = |blend, two_sided, settings: &[(&str, Value)]| {
            let mut graph = Graph::default();
            (graph.blend, graph.two_sided) = (blend, two_sided);
            for (name, value) in settings {
                graph.set(1, name, value.clone()).unwrap();
            }
            graph
        };
        let (number, color) = (Value::Number, Value::Color);
        let smooth = || ("roughness", number(0.05));
        let clear = || ("opacity", number(0.0));
        let red = || ("base_color", color([0.6, 0.05, 0.03]));
        let bends = || ("refraction", number(1.5));
        let glows = || ("emissive_color", color([0.05, 0.25, 0.4]));
        use Blend::{Additive, Translucent};
        let graphs = [
            ("air", graph(Translucent, false, &[smooth(), clear()])),
            (
                "half",
                graph(
                    Translucent,
                    false,
                    &[red(), ("opacity", number(0.5)), ("roughness", number(0.6))],
                ),
            ),
            (
                "glass",
                graph(Translucent, false, &[smooth(), clear(), bends()]),
            ),
            (
                "green glass",
                graph(
                    Translucent,
                    false,
                    &[
                        smooth(),
                        clear(),
                        bends(),
                        ("transmittance", color([0.2, 0.9, 0.4])),
                    ],
                ),
            ),
            (
                "rough glass",
                graph(
                    Translucent,
                    false,
                    &[("roughness", number(0.5)), clear(), bends()],
                ),
            ),
            (
                "added",
                graph(
                    Additive,
                    false,
                    &[
                        glows(),
                        ("base_color", color([0.0; 3])),
                        ("opacity", number(1.0)),
                    ],
                ),
            ),
            (
                "bubble",
                graph(
                    Translucent,
                    true,
                    &[red(), ("opacity", number(0.4)), ("roughness", number(0.6))],
                ),
            ),
        ];
        let samples = if gpu.is_software() { 128 } else { 1024 };
        let [realtime, _, traced, restir] = shaded_balls(&gpu, &graphs, samples);
        save_for_a_look(&realtime, "glass-realtime");
        save_for_a_look(&traced, "glass-traced");
        save_for_a_look(&restir, "glass-restir");
        let of = |picture| balls(picture, graphs.len());
        let all = of(&realtime).into_iter().zip(of(&traced)).zip(of(&restir));
        let mut wrong = Vec::new();
        for ((name, _), ((found, expected), restir)) in graphs.iter().zip(all) {
            println!(
                "{name}: {found:.1} in realtime, {expected:.1} path traced, {restir:.1} ReSTIR"
            );
            if (found - expected).abs().max_element() > 14.0
                || (restir - expected).abs().max_element() > 5.0
            {
                wrong.push(name);
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// A box around everything that glows gives the same light as a sky of that color.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn what_glows_lights_a_path_traced_scene() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let mut graph = Graph::default();
        let settings = [
            ("base_color", Value::Color([0.0; 3])),
            ("emissive_color", Value::Color([0.5, 0.4, 0.3])),
            ("roughness", Value::Number(1.0)),
        ];
        for (name, value) in settings {
            graph.set(1, name, value).unwrap();
        }
        let picture = |sky: [f32; 3], boxed: bool, bounces: u32| {
            let mut document = with_graph(graph.clone());
            document.world.fog = 0.0;
            document.objects[1].material = None;
            for object in &mut document.objects {
                object.hidden |= matches!(object.shape, Shape::Sun | Shape::Lamp);
                if let Some(settings) = &mut object.sky {
                    settings.source = SkySource::Color;
                    (settings.zenith, settings.horizon) = (sky, sky);
                }
            }
            if boxed {
                document.objects.push(Object {
                    scale: Vec3::splat(100.0),
                    material: Some(1),
                    ..Object::new(Shape::Cube)
                });
            }
            let scene = Library::new().scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let paths = PathSettings {
                samples: 64,
                denoise: false,
                denoise_static: false,
                bounces,
                ..PathSettings::default()
            };
            trace_with(&gpu, &mut renderer, &mut live, 0.0, paths)
        };
        // Also right after the last bounce that is allowed.
        for bounces in [0, 8] {
            let expected = picture([0.5, 0.4, 0.3], false, bounces);
            let found = picture([0.0; 3], true, bounces);
            let difference = found.difference(&expected);
            println!("{bounces} bounces: {difference:.2}");
            assert!(difference < 3.0, "{bounces} bounces: {difference}");
        }
    }

    #[test]
    #[ignore = "needs a graphics card, like the test above"]
    fn path_tracing_follows_its_settings() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        // Many shapes and lamps, with a floor and a mirror that throw light at each other.
        let mut document = edits().swap_remove(2);
        for (index, object) in document.objects.iter_mut().enumerate() {
            object.roughness = 0.2;
            object.metallic = index % 2 == 1;
        }
        let scene = Library::new().scene(&document, Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let mut live = Live::new(&gpu, &renderer).unwrap();
        let usual = PathSettings {
            samples: 8,
            denoise: false,
            ..PathSettings::default()
        };
        let mut trace = |paths| trace_with(&gpu, &mut renderer, &mut live, 0.0, paths);
        let expected = trace(usual);
        type Change = fn(&mut PathSettings);
        let darker: [(&str, Change); 6] = [
            ("bounces", |paths| paths.bounces = 0),
            ("diffuse", |paths| paths.diffuse = 0),
            ("glossy", |paths| paths.glossy = 0),
            ("caustics", |paths| paths.caustics = false),
            ("direct limit", |paths| paths.direct_limit = 0.1),
            ("indirect limit", |paths| paths.indirect_limit = 0.01),
        ];
        for (name, change) in darker {
            let mut paths = usual;
            change(&mut paths);
            assert!(trace(paths).sum() < expected.sum(), "{name}");
        }
        let others: [(&str, Change); 2] = [
            ("seed", |paths| paths.seed = 1),
            ("filter", |paths| paths.filter = 1.0),
        ];
        for (name, change) in others {
            let mut paths = usual;
            change(&mut paths);
            assert!(trace(paths) != expected, "{name}");
        }
        // More samples go on from fewer, and end at the same picture.
        let few = PathSettings {
            samples: 3,
            ..usual
        };
        assert!(trace(few) != expected);
        assert!(trace(usual) == expected);
    }

    /// As in the editor, where models are imported into a scene that is already being drawn.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_model_imported_later_has_its_images() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let mut library = Library::new();
        let new = |scene| Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let mut document = Document::default();
        let mut edited = new(library.scene(&document, Moves::Game));
        let mut live = Live::is_possible(&gpu).then(|| Live::new(&gpu, &edited).unwrap());
        draw(&gpu, &mut edited, 0.0);
        let file = crate::model::tests::write_square("later", [0, 1, 2, 0, 2, 3]);
        let (models, _) = library.import(&file).unwrap();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        for mut model in models {
            model.position = Vec3::new(1.5, 1.0, 0.0);
            document.objects.push(model);
        }
        let Ok(edit) = edited.edit(library.scene(&document, Moves::Game), 0.0) else {
            panic!("the import needed a new renderer");
        };
        let mut fresh = new(library.scene(&document, Moves::Game));
        let expected = draw(&gpu, &mut fresh, 0.0);
        assert!(draw(&gpu, &mut edited, 0.0).difference(&expected) < 0.1);
        if let Some(live) = &mut live {
            live.scene_changed(&gpu, &edited, edit);
            let mut fresh_live = Live::new(&gpu, &fresh).unwrap();
            let expected = trace(&gpu, &mut fresh, &mut fresh_live, 0.0);
            assert!(trace(&gpu, &mut edited, live, 0.0).difference(&expected) < 0.1);
        }
    }

    /// MetalFX writes where `wgpu` can't see it, which used to leave the first frame black.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_first_frame_with_upscaling_is_not_black() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let scene = Library::new().scene(&Document::default(), Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let first = |renderer: &mut Renderer| {
            let canvas = Canvas::new(&gpu, SIZE);
            let frame = Frame {
                settings: Settings::parse("none+sun+sky+upscaling+scale50").unwrap(),
                ..frame(renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap().sum()
        };
        assert!(first(&mut renderer) > 0, "at start");
        renderer.resize(SIZE);
        assert!(first(&mut renderer) > 0, "after a resize");
    }

    /// What is drawn without MetalFX, or once it can't be used any more.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn our_own_upscaler_gets_close_to_a_large_picture() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let scene = Library::new().scene(&Document::default(), Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let canvas = Canvas::new(&gpu, SIZE);
        let mut draw = |settings: &str, frames: u32| {
            let frame = Frame {
                settings: Settings::parse(&format!("none+sun+sky+shadows{settings}")).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.leave_metal_fx();
            for _ in 0..frames {
                renderer.draw(&canvas.view, &frame, None);
            }
            canvas.read(&gpu).unwrap()
        };
        let large = draw("", 1);
        let first = draw("+upscaling+scale50", 1);
        let settled = draw("+upscaling+scale50", 40);
        save_for_a_look(&settled, "own-upscaler");
        let [first, settled] = [first, settled].map(|it| it.difference(&large));
        println!("from the large picture: first {first}, settled {settled}");
        assert!(first < 5.0, "{first}");
        assert!(settled < 0.85 * first, "{settled}");
        // The size is only for upscaling.
        assert!(draw("+scale50", 1) == large);
    }

    /// Compares with a picture that is drawn four times as wide and high, and then made small.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn upscaling_looks_like_many_more_pixels() {
        const FINER: u32 = 4;
        let size = UVec2::new(480, 270);
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let dir = std::env::var_os("MAXIMUS_TEST_PICTURES").map(std::path::PathBuf::from);
        for name in ["outdoor", "night"] {
            let draw = |size: UVec2, settings: &str, frames: u32, moves: bool| {
                let scene = crate::scenes::by_name(name).unwrap();
                let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
                let canvas = Canvas::new(&gpu, size);
                for number in 0..frames {
                    // It always ends at the same place.
                    let back = (frames - 1 - number) as f32 / 60.0;
                    let time = 2.0 - if moves { back } else { 0.0 };
                    let frame = Frame {
                        camera: (renderer.scene.path)(time),
                        time,
                        settings: Settings::parse(settings).unwrap(),
                        grid: false,
                    };
                    renderer.draw(&canvas.view, &frame, None);
                    (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                }
                canvas.read(&gpu).unwrap()
            };
            let plain = "none+sun+lights+sky+culling+shadows+clusters";
            let fine = draw(size * FINER, plain, 1, false).smaller(FINER);
            for (moves, way) in [(false, ""), (true, ""), (false, "+dlss"), (true, "+dlss")] {
                if !way.is_empty() && gpu.dlss.is_none() {
                    continue;
                }
                let off = |scale: u32| {
                    let picture = draw(size * scale / 100, plain, 1, false);
                    picture.enlarged(size).difference(&fine)
                };
                let on = |scale: u32| {
                    let settings = format!("{plain}+upscaling+scale{scale}{way}");
                    let picture = draw(size, &settings, 40, moves);
                    if let Some(dir) = &dir {
                        let name = format!("{name}-{scale}-{moves}{way}.png");
                        picture.save(&dir.join(name)).unwrap();
                    }
                    picture.difference(&fine)
                };
                let [off_50, off_67, off_100] = [50, 67, 100].map(off);
                let [on_50, on_67, on_100] = [50, 67, 100].map(on);
                println!(
                    "{name}{way}, moves: {moves}. Off: {off_50} at 50%, {off_67} at 67%, {off_100} at \
                     100%. On: {on_50}, {on_67}, {on_100}"
                );
                assert!(on_50 < off_50 && on_67 < off_67);
                // With every pixel drawn, all there is to gain are smooth edges. While something
                // moves they are also a little soft, which counts as much where edges are few.
                assert!(on_100 < off_100 * if moves { 1.5 } else { 1.0 });
            }
            if let Some(dir) = &dir {
                fine.save(&dir.join(format!("{name}-fine.png"))).unwrap();
            }
        }
    }

    /// The sky has no depth or motion of its own. Fine specks show if it is read at the wrong place.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn upscaling_keeps_a_detailed_sky_sharp() {
        use crate::{environment::Environment, scene::SkyMap};
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let mut random = 12345u32;
        let specks = image::Rgb32FImage::from_fn(2048, 1024, |_, _| {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            image::Rgb(
                [if (random >> 16).is_multiple_of(3) {
                    0.8
                } else {
                    0.05
                }; 3],
            )
        });
        let specks = Arc::new(Environment::new(specks));
        let draw = |size: UVec2, settings: &str, frames: u32| {
            let mut scene = crate::scenes::by_name("demo").unwrap();
            let sky = scene.sky.clone();
            scene.environment = Some(specks.clone());
            scene.sky = Arc::new(move |time| Sky {
                map: Some(SkyMap {
                    turn: 0.7,
                    strength: 1.0,
                    background: true,
                }),
                ..sky(time)
            });
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            let canvas = Canvas::new(&gpu, size);
            let frame = Frame {
                camera: Camera::new(Vec3::new(0.0, 3.0, 0.0), Vec3::new(3.0, 5.0, 1.0)),
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            for _ in 0..frames {
                renderer.draw(&canvas.view, &frame, None);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            }
            canvas.read(&gpu).unwrap()
        };
        let size = UVec2::new(480, 270);
        let fine = draw(size * 4, "none+sky", 1).smaller(4);
        let ways = [""].into_iter().chain(gpu.dlss.as_ref().map(|_| "+dlss"));
        for (scale, way) in ways.flat_map(|way| [50, 67, 100].map(|scale| (scale, way))) {
            let off = draw(size * scale / 100, "none+sky", 1)
                .enlarged(size)
                .difference(&fine);
            let settings = format!("none+sky+upscaling+scale{scale}{way}");
            let on = draw(size, &settings, 64).difference(&fine);
            println!("{scale}%{way}: {off} without, {on} with");
            assert!(on < off * 0.75, "{scale}%{way}: {off} without, {on} with");
        }
    }

    #[test]
    fn only_a_jump_of_the_camera_is_a_cut() {
        let at = |x: f32, towards: Vec3| {
            let position = Vec3::new(x, 2.0, 0.0);
            Camera::new(position, position + towards)
        };
        let before = at(0.0, Vec3::NEG_Z);
        // A fast car, and a fast turn of the mouse.
        assert!(!is_cut(&before, &at(3.0, Vec3::NEG_Z), 0.0));
        assert!(!is_cut(&before, &at(0.0, Vec3::new(0.5, 0.0, -1.0)), 0.0));
        assert!(is_cut(&before, &at(50.0, Vec3::NEG_Z), 0.0));
        // Flying over a landscape at 1000 m/s.
        assert!(!is_cut(&before, &at(17.0, Vec3::NEG_Z), 16.0));
        assert!(is_cut(&before, &at(0.0, Vec3::X), 0.0));
    }

    /// Compares what DLSS makes up with what is there at that moment.
    #[test]
    #[ignore = "needs a program built with DLSS, and a graphics card that can do it"]
    fn made_up_pictures_are_in_between() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = UVec2::new(1280, 720);
        let dir = std::env::var_os("MAXIMUS_TEST_PICTURES").map(std::path::PathBuf::from);
        let plain = "none+sun+lights+sky+culling+shadows+clusters+upscaling+scale100";
        for name in ["outdoor", "indoor"] {
            let scene = crate::scenes::by_name(name).unwrap();
            let mut renderer = Renderer::new(&gpu, scene.clone(), picture::FORMAT, size);
            let most = renderer.most_frames();
            if most < 2 {
                println!("no pictures can be made up here");
                return;
            }
            let canvas = Canvas::new(&gpu, size);
            let wait = || {
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .unwrap()
            };
            // Slow enough that much moves between two pictures.
            let step = 1.0 / 20.0;
            let (from, to) = (2.0, 2.0 + step);
            let at = |time: f32| Frame {
                camera: (scene.path)(time),
                time,
                settings: Settings::parse(&format!("{plain}+dlss+frames{most}")).unwrap(),
                grid: false,
            };
            // As it is without DLSS Frame Generation. All of them arrive there the same way.
            let truth = |time: f32| {
                let mut renderer = Renderer::new(&gpu, scene.clone(), picture::FORMAT, size);
                for before in (0..20).rev() {
                    renderer.draw(&canvas.view, &at(time - before as f32 * step), None);
                    wait();
                }
                canvas.read(&gpu).unwrap()
            };
            let (first, last) = (truth(from), truth(to));
            for shown in 2..=most {
                renderer.previous = None;
                for before in (0..20).rev() {
                    renderer.draw(&canvas.view, &at(to - before as f32 * step), None);
                    for index in 1..shown {
                        let texture = renderer.make_up(&canvas.view, index, shown - 1).unwrap();
                        let texture = texture.texture().clone();
                        wait();
                        if before > 0 {
                            continue;
                        }
                        let picture = Picture::read(&gpu, &texture, UVec2::ZERO, size).unwrap();
                        let time = from + step * index as f32 / shown as f32;
                        let real = truth(time);
                        let [made, old, new] =
                            [&picture, &first, &last].map(|other| real.difference(other));
                        println!(
                            "{name}, {index} of {shown}: {made} made up, {old} the one before, \
                             {new} the one after"
                        );
                        if let Some(dir) = &dir {
                            let name = format!("{name}-{index}-of-{shown}");
                            picture
                                .save(&dir.join(format!("{name}-made-up.png")))
                                .unwrap();
                            real.save(&dir.join(format!("{name}-real.png"))).unwrap();
                        }
                        assert!(made < old.min(new), "{name}, {index} of {shown}");
                    }
                }
            }
        }
    }

    /// Turns block compression off, for graphics cards that can't read compressed images.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn images_look_the_same_without_block_compression() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let features = gpu.device.features();
        let compression = wgpu::Features::TEXTURE_COMPRESSION_BC;
        assert!(features.contains(compression));
        let mut library = Library::new();
        let file = crate::model::tests::write_square("plain", [0, 1, 2, 0, 2, 3]);
        let (models, _) = library.import(&file).unwrap();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let mut document = Document::default();
        let without = document.clone();
        for mut model in models {
            model.position = Vec3::new(1.5, 1.0, 0.0);
            document.objects.push(model);
        }
        let picture = |gpu: &Gpu, document| {
            let scene = library.scene(document, Moves::Game);
            draw(
                gpu,
                &mut Renderer::new(gpu, scene, picture::FORMAT, SIZE),
                0.0,
            )
        };
        let expected = picture(&gpu, &document);
        assert!(picture(&gpu, &without).difference(&expected) > 1.0);
        let descriptor = wgpu::DeviceDescriptor {
            required_features: features - compression,
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(gpu.adapter.request_device(&descriptor)).unwrap();
        let plain = Gpu {
            device,
            queue,
            ..gpu
        };
        assert!(picture(&plain, &document).difference(&expected) < 0.1);
    }

    /// A scene that moved for a while, next to one that was made the way it is then.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn keys_look_like_an_object_that_was_changed() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let library = Library::new();
        let mut moving = Document::default();
        moving.clips.push(Clip::default());
        for (object, property, value) in [
            (1, Property::Location, Vec3::new(1.0, 1.0, 0.5)),
            (1, Property::Color, Vec3::new(0.8, 0.1, 0.1)),
            (1, Property::Glow, Vec3::splat(2.0)),
            (2, Property::Location, Vec3::new(1.0, 2.0, 1.0)),
            (2, Property::Power, Vec3::splat(9.0)),
        ] {
            let object = &mut moving.objects[object];
            let key = |time, value| Key {
                time,
                value,
                easing: Easing::Linear,
            };
            object.tracks.push(Track {
                clip: 0,
                property,
                keys: vec![key(0.0, property.of(object)), key(1.0, value)],
            });
        }
        let mut still = moving.clone();
        for object in &mut still.objects {
            *object = moving.posed(object, Moves::Game, 1.0);
            object.tracks.clear();
        }
        let new = |document: &Document| fresh(&gpu, &library, document, SIZE);
        let [mut moving, mut still] = [&moving, &still].map(new);
        let start = draw(&gpu, &mut moving, 0.0);
        let expected = draw(&gpu, &mut still, 1.0);
        assert!(start != expected);
        assert!(draw(&gpu, &mut moving, 1.0) == expected);
        if Live::is_possible(&gpu) {
            let [mut live, mut still_live] =
                [&moving, &still].map(|known| Live::new(&gpu, known).unwrap());
            let start = trace(&gpu, &mut moving, &mut live, 0.0);
            let expected = trace(&gpu, &mut still, &mut still_live, 1.0);
            assert!(start != expected);
            assert!(trace(&gpu, &mut moving, &mut live, 1.0) == expected);
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn virtualized_geometry_draws_the_same_with_fewer_triangles() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        for name in ["demo", "outdoor", "stress"] {
            let scene = crate::scenes::by_name(name).unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let canvas = Canvas::new(&gpu, SIZE);
            let [whole, clustered] = [false, true].map(|on| {
                let mut frame = frame(&renderer, 0.0);
                frame.settings.switch("virtualizedgeometry", on);
                frame.settings.switch("gi", false);
                frame.settings.switch("upscaling", false);
                renderer.number = 0;
                renderer.previous = None;
                renderer.draw(&canvas.view, &frame, None);
                canvas.read(&gpu).unwrap()
            });
            let (clusters, triangles) = renderer.shared.virtualized.as_ref().unwrap().counts(&gpu);
            // The others have nothing with so many triangles that clusters are worth it.
            assert_eq!(clusters > 0 && triangles > 0, name == "outdoor", "{name}");
            let difference = whole.sum().abs_diff(clustered.sum()) as f64 / whole.sum() as f64;
            println!("{name}: {clusters} clusters, {triangles} triangles, {difference}");
            assert!(difference < 0.02, "{name}: {difference}");
        }
    }

    /// Those of whole meshes and of clusters.
    fn triangles_drawn(renderer: &Renderer, gpu: &Gpu) -> u64 {
        let clusters = renderer.shared.virtualized.as_ref();
        let clusters = clusters.filter(|_| renderer.clustered);
        renderer.shared.visibility.counts(gpu)[1]
            + clusters.map_or(0, |clusters| u64::from(clusters.counts(gpu).1))
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn clusters_that_are_hidden_come_back_at_once() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        for name in ["outdoor", "stress"] {
            let new = || {
                let scene = crate::scenes::by_name(name).unwrap();
                Renderer::new(&gpu, scene, picture::FORMAT, size)
            };
            let (mut all, mut fewer) = (new(), new());
            let mut triangles = [0; 2];
            // It turns and moves quickly, so that much comes into sight in every frame.
            for step in 0..12 {
                let turn = step as f32 * 0.3;
                let from = Vec3::new(turn * 2.0, 1.2, 6.0 - turn);
                let camera = Camera::new(from, from + Vec3::new(turn.sin(), -0.1, -turn.cos()));
                let draw = |renderer: &mut Renderer, extra: &str| {
                    let settings = format!("none+sun+sky+culling+lod+virtualizedgeometry{extra}");
                    let frame = Frame {
                        camera,
                        settings: Settings::parse(&settings).unwrap(),
                        ..frame(renderer, 0.0)
                    };
                    renderer.draw(&canvas.view, &frame, None);
                    canvas.read(&gpu).unwrap()
                };
                let expected = draw(&mut all, "");
                let found = draw(&mut fewer, "+occlusion");
                let difference = found.difference(&expected);
                // About one pixel at an edge. A hole would be much more.
                assert!(difference < 0.2, "{name}, step {step}: {difference}");
                for (sum, renderer) in triangles.iter_mut().zip([&all, &fewer]) {
                    *sum += triangles_drawn(renderer, &gpu);
                }
            }
            println!(
                "{name}: {} triangles instead of {}",
                triangles[1], triangles[0]
            );
            assert!(triangles[1] < triangles[0], "{name}");
        }
    }

    /// Glass comes after the solid objects, often in the same group of 64 that is culled.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn glass_is_not_drawn_as_solid_clusters_too() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let canvas = Canvas::new(&gpu, SIZE);
        let [without, with] = [false, true].map(|has_glass| {
            let mut document = with_graph(Graph {
                blend: Blend::Translucent,
                ..Graph::default()
            });
            document.objects[1].shape = Shape::Sphere;
            document.objects[1].position = Vec3::Y * 50.0;
            let mut wall = Object::new(Shape::Cube);
            wall.position = Vec3::new(0.0, 50.0, -3.0);
            document.objects.push(wall);
            if !has_glass {
                document.objects.remove(1);
            }
            let scene = Library::new().scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut frame = Frame {
                settings: Settings::parse("none+sky+virtualizedgeometry").unwrap(),
                ..frame(&renderer, 0.0)
            };
            frame.camera = Camera::new(Vec3::new(0.0, 50.0, 4.0), Vec3::Y * 50.0);
            renderer.draw(&canvas.view, &frame, None);
            renderer.shared.virtualized.as_ref().unwrap().counts(&gpu).0
        });
        assert!(without > 0);
        assert_eq!(with, without);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn tiny_triangles_look_the_same_from_the_shader() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        if !SmallTriangles::is_possible(&gpu.device) {
            println!("skipped: no 64-bit atomics");
            return;
        }
        // Everything in the demo and the stress test is simple enough to be drawn whole.
        for name in ["outdoor"] {
            let scene = crate::scenes::by_name(name).unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let canvas = Canvas::new(&gpu, SIZE);
            let mut frame = frame(&renderer, 0.0);
            frame.settings =
                Settings::parse("none+sun+sky+culling+lod+virtualizedgeometry").unwrap();
            let mut draw = |size: f32| {
                renderer.prepare_clusters();
                let virtualized = renderer.shared.virtualized.as_mut().unwrap();
                assert!(virtualized.draw_small(size));
                renderer.number = 0;
                renderer.previous = None;
                renderer.draw(&canvas.view, &frame, None);
                let virtualized = renderer.shared.virtualized.as_ref().unwrap();
                (
                    canvas.read(&gpu).unwrap(),
                    virtualized.counts(&gpu),
                    virtualized.small(&gpu),
                )
            };
            let (usual, counts, none) = draw(0.0);
            let (shader, same_counts, some) = draw(64.0);
            assert_eq!((none, counts), (0, same_counts), "{name}");
            let difference = usual.difference(&shader);
            println!("{name}: {some} of {} clusters, {difference}", counts.0);
            assert!(some > 0, "{name}");
            assert!(difference < 1.0, "{name}: {difference}");
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn impostors_look_like_the_meshes() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        for name in ["outdoor", "stress"] {
            let scene = crate::scenes::by_name(name).unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            let mut look = |settings: &str| {
                let mut camera = (renderer.scene.path)(0.0);
                // Higher, so that more is in view.
                camera.position.y += 6.0;
                renderer.previous = None;
                renderer.number = 0;
                let frame = Frame {
                    camera,
                    settings: Settings::parse(settings).unwrap(),
                    ..frame(&renderer, 0.0)
                };
                renderer.draw(&canvas.view, &frame, None);
                let picture = canvas.read(&gpu).unwrap();
                let count = renderer.shared.impostors.as_ref();
                (picture, count.map_or(0, |impostors| impostors.count(&gpu)))
            };
            let base = "low-upscaling+scale100";
            let (meshes, _) = look(base);
            let (flat, count) = look(&format!("{base}+impostors"));
            let (clustered, _) = look(&format!("{base}+impostors+virtualizedgeometry"));
            // What they hide shows how much of the picture they are.
            save_for_a_look(&meshes, &format!("impostors-{name}-without"));
            save_for_a_look(&flat, &format!("impostors-{name}-with"));
            let far = meshes.difference(&flat);
            println!("{name}: {count} impostors, difference {far} path tracer:");
            assert!(count > 100, "{name}: {count}");
            assert!(far < 9.0, "{name}: {far}");
            let light = flat.sum() as f64 / meshes.sum() as f64;
            assert!((light - 1.0).abs() < 0.02, "{name}: {light}");
            assert!(clustered.difference(&flat) < 8.0);
            let (tiles, _) = look(&format!("{base}+impostors+virtualtexturing"));
            assert!(tiles.difference(&flat) < 1.0);
            assert!(look(base).0 == meshes);
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn impostors_lean_with_the_wind() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let mut scene = crate::scenes::by_name("outdoor").unwrap();
        let sky = scene.sky.clone();
        scene.sky = Arc::new(move |time| {
            let mut sky = sky(time);
            sky.weather.wind = 25.0;
            sky
        });
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let mut look = |settings: &str| {
            let mut camera = (renderer.scene.path)(0.0);
            camera.position.y += 6.0;
            renderer.previous = None;
            renderer.number = 0;
            let frame = Frame {
                camera,
                settings: Settings::parse(&format!("low-upscaling+scale100{settings}")).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        // Pictures that stood still in the wind were 0.44 off, against 0.33 for both without it and when they lean.
        let off = |a: &Picture, b: &Picture| {
            let errors = a.coarse_error(b, 4);
            errors.iter().map(|error| error.abs()).sum::<f32>() / errors.len() as f32
        };
        let calm = off(&look(""), &look("+impostors"));
        let meshes = look("+wind");
        let flat = look("+wind+impostors");
        save_for_a_look(&meshes, "impostors-wind-without");
        save_for_a_look(&flat, "impostors-wind-with");
        let windy = off(&meshes, &flat);
        println!("difference from the meshes: {calm} without wind, {windy} with it");
        assert!(windy < calm * 1.1, "{calm}, {windy}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn voxels_look_like_the_leaves() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let name = "outdoor";
        let scene = crate::scenes::by_name(name).unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let mut look = |settings: &str| {
            let mut camera = (renderer.scene.path)(0.0);
            camera.position.y += 6.0;
            renderer.previous = None;
            renderer.number = 0;
            let frame = Frame {
                camera,
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            let picture = canvas.read(&gpu).unwrap();
            let count = renderer.shared.voxels.as_ref();
            (picture, count.map_or([0; 5], |voxels| voxels.counts(&gpu)))
        };
        let base = "low-upscaling+scale100";
        let (meshes, _) = look(base);
        let (voxels, counts) = look(&format!("{base}+voxeltrees"));
        let (clustered, _) = look(&format!("{base}+voxeltrees+virtualizedgeometry"));
        save_for_a_look(&meshes, &format!("voxels-{name}-without"));
        save_for_a_look(&voxels, &format!("voxels-{name}-with"));
        // Which of many tiny leaves a pixel shows differs, so small squares of pixels are compared.
        let average = |errors: Vec<f32>| {
            errors.iter().map(|error| error.abs()).sum::<f32>() / errors.len() as f32
        };
        let far = average(meshes.coarse_error(&voxels, 8));
        let light = voxels.sum() as f64 / meshes.sum() as f64;
        println!("{name}: chunks {counts:?}, difference {far}, light {light}");
        assert!(counts[0] > 100, "{name}: {counts:?}");
        assert!(far < 3.0, "{name}: {far}");
        assert!((light - 1.0).abs() < 0.02, "{name}: {light}");
        assert!(clustered.difference(&voxels) < 8.0);
        assert!(look(base).0 == meshes);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn impostors_follow_edits() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let canvas = Canvas::new(&gpu, SIZE);
        let library = Library::new();
        let mut document = Document::default();
        for (index, shape) in [Shape::Tree, Shape::Torus].into_iter().enumerate() {
            let mut object = Object::new(shape);
            object.position = Vec3::new(index as f32 * 3.0, 1.0, 0.0);
            document.objects.push(object);
        }
        let mut documents = vec![document.clone()];
        // Another color, another shape, one more, and one less.
        document.objects[3].color = [0.9, 0.1, 0.1];
        documents.push(document.clone());
        document.objects[3].shape = Shape::Sphere;
        documents.push(document.clone());
        let mut object = Object::new(Shape::Rock);
        object.position = Vec3::new(-3.0, 1.0, 0.0);
        document.objects.push(object);
        documents.push(document.clone());
        document.objects.remove(2);
        documents.push(document);
        let draw = |renderer: &mut Renderer| {
            renderer.number = 0;
            renderer.previous = None;
            let camera = Camera::new(Vec3::new(0.0, 20.0, 60.0), Vec3::ZERO);
            let settings = Settings::parse("none+sun+sky+shadows+impostors").unwrap();
            let frame = Frame {
                camera,
                settings,
                ..frame(renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            let count = renderer.shared.impostors.as_ref().unwrap().count(&gpu);
            (canvas.read(&gpu).unwrap(), count)
        };
        let new = |document: &Document| fresh(&gpu, &library, document, SIZE);
        let mut edited = new(&documents[0]);
        for (index, document) in documents.iter().enumerate() {
            let scene = library.scene(document, Moves::Game);
            assert!(edited.edit(scene, 0.0).is_ok(), "edit {index}");
            let (picture, count) = draw(&mut edited);
            assert!(count > 1, "edit {index}: {count}");
            assert!((picture, count) == draw(&mut new(document)), "edit {index}");
        }
    }

    /// 1.2 km of streets between houses, with detailed things in them.
    fn city() -> Scene {
        let stress = crate::scenes::by_name("stress").unwrap();
        let mut scene = Scene::new(
            "city",
            move |time| (stress.sky)(time),
            |time| {
                let position = Vec3::new(3.0 * time, 1.7, 0.0);
                Camera::new(position, position + Vec3::new(1.0, 0.02, 0.1))
            },
        );
        let ball = scene.mesh(crate::mesh::sphere(40));
        let cube = scene.mesh(crate::mesh::cube());
        let plane = scene.mesh(crate::mesh::plane());
        let gray = scene.material(crate::scene::Material::plain([0.5; 3], 0.8));
        let mut random = crate::random::Random::new(3);
        let place = |scale: Vec3, position: Vec3| {
            Mat4::from_scale_rotation_translation(scale, glam::Quat::IDENTITY, position)
        };
        scene.add(plane, gray, place(Vec3::splat(1200.0), Vec3::ZERO));
        for row in -20..20 {
            for column in -20..20 {
                let corner = Vec3::new(column as f32, 0.0, row as f32) * 30.0;
                let height = random.between(8.0, 30.0);
                let house = Vec3::new(15.0, height * 0.5, 15.0);
                scene.add(
                    cube,
                    gray,
                    place(Vec3::new(20.0, height, 20.0), corner + house),
                );
                for _ in 0..12 {
                    let along = random.between(0.0, 30.0);
                    let across = random.between(-4.0, 4.0);
                    let (x, z) = if random.unit() < 0.5 {
                        (along, across)
                    } else {
                        (across, along)
                    };
                    let size = random.between(0.2, 0.6);
                    scene.add(
                        ball,
                        gray,
                        place(Vec3::splat(size), corner + Vec3::new(x, size, z)),
                    );
                }
            }
        }
        scene
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn hidden_objects_are_not_drawn_and_not_missed() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        for (name, hides_much) in [
            ("stress", true),
            ("city", true),
            ("indoor", false),
            ("outdoor", false),
        ] {
            let scene = || crate::scenes::by_name(name).unwrap_or_else(city);
            let [mut plain, mut hiding] =
                [0; 2].map(|_| Renderer::new(&gpu, scene(), picture::FORMAT, size));
            // The camera also jumps, so what was seen before is of no use.
            for (step, time) in [1.0f32, 1.02, 1.04, 1.06, 5.0, 5.02, 1.0]
                .into_iter()
                .enumerate()
            {
                let draw = |renderer: &mut Renderer, on: bool| {
                    let mut frame = frame(renderer, time);
                    frame.settings = Settings::parse("none+sun+lod+culling").unwrap();
                    frame.settings.switch("occlusion", on);
                    renderer.draw(&canvas.view, &frame, None);
                    let picture = canvas.read(&gpu).unwrap();
                    (picture, renderer.shared.visibility.counts(&gpu))
                };
                let (expected, all) = draw(&mut plain, false);
                let (found, some) = draw(&mut hiding, true);
                let difference = found.difference(&expected);
                println!("{name} {step} in path tracer: {all:?} to {some:?}, {difference}");
                save_for_a_look(&expected, "occlusion-off");
                save_for_a_look(&found, "occlusion-on");
                assert!(difference < 0.01, "{name} {step}: {difference}");
                assert!(some[0] <= all[0]);
                // The first frame draws everything, and the second what that one drew.
                if hides_much && (2..4).contains(&step) {
                    assert!(some[1] < all[1] * 3 / 4);
                }
            }
        }
    }

    /// Draws an example with a look.
    fn film_picture(gpu: &Gpu, name: &str, look: Look, settings: &str) -> Picture {
        let size = SIZE * 4;
        let mut document = {
            let scene = crate::scenes::by_name(name).unwrap();
            Document::from_example(&scene, crate::scenes::shapes(name))
        };
        document.world.look = look;
        let view = crate::scenes::by_name(name).unwrap().path;
        let scene = Library::new().scene(&document, Moves::Game);
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, size);
        let canvas = Canvas::new(gpu, size);
        let frame = Frame {
            camera: view(4.5),
            settings: Settings::parse(settings).unwrap(),
            ..frame(&renderer, 0.0)
        };
        renderer.draw_settled(&canvas.view, &frame);
        canvas.read(gpu).unwrap()
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_look_changes_the_picture_only_when_it_is_on() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        for name in ["outdoor", "night"] {
            let plain = film_picture(&gpu, name, Look::default(), "high");
            let off = film_picture(&gpu, name, crate::sky::LOOKS[1].1, "high-film");
            assert!(plain == off, "{name}");
            for (look, settings) in crate::sky::LOOKS {
                let picture = film_picture(&gpu, name, settings, "high");
                save_for_a_look(&picture, &format!("look-{name}-{look}"));
                assert_eq!(picture == plain, look == "Plain", "{name} {look}");
            }
        }
        // Each part by itself does what it says.
        let with = |change: &dyn Fn(&mut Look)| {
            let mut look = Look::default();
            change(&mut look);
            film_picture(&gpu, "night", look, "high").brightness()
        };
        let plain = with(&|_| {});
        assert!(with(&|look| look.film_tone = true) != plain);
        assert!(with(&|look| look.vignette = 1.0) < plain);
        assert!((with(&|look| look.temperature = 0.3) - plain).abs() < 5.0);
        assert!((with(&|look| look.grain = 1.0) - plain).abs() < 3.0);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_bright_screen_only_changes_what_is_bright() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 2;
        let canvas = Canvas::new(&gpu, size);
        let usage = Usage::RENDER_ATTACHMENT | Usage::COPY_SRC;
        let bright = gfx::texture(&gpu.device, "bright", size.into(), HDR_FORMAT, usage);
        for (name, film_tone) in [("night", false), ("night", true), ("outdoor", false)] {
            let mut scene = crate::scenes::by_name(name).unwrap();
            let sky = scene.sky.clone();
            scene.sky = Arc::new(move |time| {
                let mut sky = sky(time);
                sky.look.film_tone = film_tone;
                sky
            });
            let camera = (scene.path)(4.5);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            let frame = Frame {
                camera,
                settings: Settings::parse("high").unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            let first = canvas.read(&gpu).unwrap();
            renderer.draw_settled(&canvas.view, &frame);
            let usual = canvas.read(&gpu).unwrap();
            let drift = usual.difference(&first);
            // The same once more, because upscaling and exposure go on with every frame.
            let mut look = |white| {
                renderer.show_brighter(&canvas.view, Some(&bright), white);
                renderer.draw_settled(&canvas.view, &frame);
                let again = canvas.read(&gpu).unwrap();
                let changed = again.difference(&usual);
                println!("{name}: {changed}, and {drift} by itself");
                assert!(changed < drift + 0.5, "{name}: the usual picture changed");
                let (row, bytes) =
                    Picture::read_rows(&gpu, bright.texture(), UVec2::ZERO, size).unwrap();
                let pixels: Vec<f32> = bytes
                    .chunks(row as usize)
                    .flat_map(|row| row[..size.x as usize * 8].as_chunks::<8>().0)
                    .flat_map(|pixel| {
                        [0, 2, 4]
                            .map(|at| half::f16::from_le_bytes([pixel[at], pixel[at + 1]]).to_f32())
                    })
                    .collect();
                let most = pixels.iter().copied().fold(0.0, f32::max);
                let sums = (again.pixels().as_flattened().iter()).zip(&pixels).fold(
                    [0.0, 0.0],
                    |[sum, all], (a, b)| {
                        // In the numbers of the usual picture.
                        let shown =
                            255.0_f32 * (1.055_f32 * b.max(0.0).powf(1.0 / 2.4) - 0.055).max(0.0);
                        let counts = *a > 20 && *a < 170;
                        match counts {
                            true => [sum + (shown - f32::from(*a)).abs(), all + 1.0],
                            false => [sum, all],
                        }
                    },
                );
                println!(
                    "{name}, film {film_tone}, {white}: up to {most}, off by {}",
                    sums[0] / sums[1]
                );
                (most, sums[0] / sums[1])
            };
            let (most, off) = look(1.0);
            assert!(most <= 1.001 && off < 1.0, "{name}: {most}, {off}");
            let (most, off) = look(4.0);
            assert!(most <= 4.01 && off < 2.0, "{name}: {most}, {off}");
            if name == "night" {
                assert!(
                    most > 2.0,
                    "{name}: lamps only get {most} times as bright as white"
                );
            }
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn distant_shadows_that_take_turns_look_the_same() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = SIZE * 2;
        let canvas = Canvas::new(&gpu, size);
        let scene = crate::scenes::by_name("outdoor").unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let settings = Settings::parse("none+sun+sky+culling+shadows+lod").unwrap();
        let mut worst = 0.0_f32;
        let mut kept = 0;
        for number in 0..12 {
            let time = 2.0 + number as f32 / 60.0;
            let frame = Frame {
                camera: (renderer.scene.path)(time),
                time,
                settings,
                grid: false,
            };
            renderer.draw(&canvas.view, &frame, None);
            let picture = canvas.read(&gpu).unwrap();
            let known = renderer.known_shadows.take().unwrap();
            kept += known.drawn.iter().filter(|drawn| !**drawn).count();
            // The same again with every part drawn.
            renderer.draw(&canvas.view, &frame, None);
            let expected = canvas.read(&gpu).unwrap();
            renderer.known_shadows = Some(known);
            worst = worst.max(picture.difference(&expected));
        }
        println!("most difference from drawing all: {worst}");
        assert_eq!(kept, 11);
        assert!(worst < 0.5, "{worst}");
        // Once everything stands still, there is no difference at all.
        let frame = Frame {
            settings,
            ..frame(&renderer, 3.0)
        };
        for _ in 0..3 {
            renderer.draw(&canvas.view, &frame, None);
        }
        // And nothing has to be drawn.
        let known = renderer.known_shadows.unwrap();
        assert_eq!(known.drawn, [false; shadows::CASCADES]);
        let still = canvas.read(&gpu).unwrap();
        renderer.known_shadows = None;
        renderer.draw(&canvas.view, &frame, None);
        assert!(still == canvas.read(&gpu).unwrap());
    }

    /// Draws of nothing are left out, but none that the graphics card needs.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn only_draws_of_nothing_are_left_out() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let canvas = Canvas::new(&gpu, SIZE);
        // Spread out, small and large, and each with a mesh of its own, like characters.
        let mut scene = crate::scenes::by_name("night").unwrap();
        let mut random = 1_u32;
        let mut next = || {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (random >> 8) as f32 / (1 << 24) as f32
        };
        let simplest = scene
            .meshes
            .iter()
            .max_by_key(|mesh| mesh.lods.len())
            .unwrap();
        let detailed = crate::mesh::Mesh::clone(simplest);
        for _ in 0..120 {
            scene.meshes.push(Arc::new(detailed.clone()));
            let place = Vec3::new(next() - 0.5, next() * 0.2, next() - 0.5) * 90.0;
            scene.objects.push(crate::scene::Object {
                mesh: scene.meshes.len() - 1,
                transform: Mat4::from_scale_rotation_translation(
                    Vec3::splat(0.2 + next() * 3.0),
                    glam::Quat::from_rotation_y(next() * 6.0),
                    place,
                ),
                ..scene.objects[0].clone()
            });
        }
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        for settings in [
            "none+sun+sky+lights+clusters+culling+lod+shadows+lampshadows",
            "none+sun+sky+lights+clusters+culling+lod+shadows+lampshadows+occlusion",
            "none+sun+sky+shadows+lod",
        ] {
            for turn in 0..3 {
                let mut frame = Frame {
                    settings: Settings::parse(settings).unwrap(),
                    ..frame(&renderer, turn as f32)
                };
                let way =
                    Vec3::from_array([[1.0, 0.0, 0.3], [-0.4, 0.0, 1.0], [0.0, -1.0, 0.1]][turn]);
                // Somewhere, right at one of the objects, and inside one.
                let one = renderer.scene.objects.last().unwrap();
                let (size, _, middle) = one.transform.to_scale_rotation_translation();
                let place = match turn {
                    0 => Vec3::new(2.0, 3.0, 2.0),
                    turn => middle - way.normalize() * size.x * [0.0, 1.05, 0.1][turn],
                };
                frame.camera = Camera::new(place, place + way);
                renderer.draw(&canvas.view, &frame, None);
                let lamps = (0..lamp_shadows::VIEWS)
                    .filter(|side| renderer.lamp_sides >> side & 1 == 1)
                    .map(|side| visibility::FIRST_LAMP_VIEW + side);
                let mut views: Vec<usize> = (0..visibility::FIRST_LAMP_VIEW).collect();
                if settings.contains("lampshadows") {
                    views.extend(lamps);
                }
                let [kept, all] = renderer.shared.visibility.check_foreseen(&gpu, &views);
                println!("{settings}, {turn}: {kept} of {all} draws");
                assert!(
                    !settings.contains("culling") || kept * 4 < all,
                    "{kept} of {all}"
                );
            }
        }
    }

    /// On a Mac, rays hit a character's last shape until the next one is ready beside it.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn characters_that_take_turns_catch_up() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let size = SIZE * 2;
        let canvas = Canvas::new(&gpu, size);
        let mut library = Library::new();
        let file = crate::model::tests::write_pillar("turns");
        let mut pillar = library.import(&file).unwrap().0.remove(0);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        pillar.animator.as_mut().unwrap().clip = "Lean".into();
        let mut document = Document::default();
        document.objects.push(pillar);
        let scene = library.scene(&document, Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let poses = |renderer: &Renderer| renderer.shared.world.as_ref().unwrap().poses_shown();
        let at = |renderer: &Renderer, time: f32| {
            let mut frame = Frame {
                settings: Settings::parse("none+lights+clusters+manylights").unwrap(),
                ..frame(renderer, time)
            };
            frame.settings.switch("gi", false);
            frame.settings.switch("upscaling", false);
            frame
        };
        let first = at(&renderer, 0.0);
        renderer.draw_settled(&canvas.view, &first);
        let before = poses(&renderer);
        renderer.bends_in_turns = true;
        renderer.shared.world.as_mut().unwrap().turns_aside = true;
        // It goes on moving, so that several turns are under way at once.
        let mut seen = vec![before.clone()];
        for step in 1..=24 {
            let next = at(&renderer, step as f32 * 0.02);
            renderer.draw(&canvas.view, &next, None);
            seen.push(poses(&renderer));
        }
        seen.dedup();
        assert!(seen.len() > 3, "{seen:?}");
        // Then it stands still, and rays hit what the camera sees.
        for _ in 0..12 {
            let next = at(&renderer, 0.48);
            renderer.draw(&canvas.view, &next, None);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        let data = &renderer.shared.data;
        let wanted: Vec<u64> = data.meshes.iter().map(|mesh| mesh.pose).collect();
        assert_eq!(poses(&renderer), wanted);
        let taken = canvas.read(&gpu).unwrap();
        let last = at(&renderer, 0.48);
        renderer.draw_settled(&canvas.view, &last);
        let difference = canvas.read(&gpu).unwrap().difference(&taken);
        println!("{difference} off");
        assert!(difference < 1.0, "{difference}");
    }

    /// The same scene with meshes that were bent by the processor, which stay as they are.
    fn bent(mut scene: Scene, time: f32) -> Scene {
        for character in std::mem::take(&mut scene.characters) {
            let joints = character.joints_at(time);
            let face = character.face_at(time);
            for mesh in character.meshes {
                let own = &scene.meshes[mesh];
                let skin = crate::faces::shaped(own, &character.rig.face, &face);
                let own = own.bent(&skin, &joints);
                scene.meshes[mesh] = Arc::new(own);
            }
        }
        scene
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn characters_bend_like_on_the_processor() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let mut library = Library::new();
        let file = crate::model::tests::write_pillar_with_face("bent");
        let mut pillar = library.import(&file).unwrap().0.remove(0);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let animator = pillar.animator.as_mut().unwrap();
        animator.clip = "Lean".into();
        animator.face.insert("Bulge".into(), -0.1);
        pillar.position = Vec3::new(0.5, 0.0, 0.5);
        let mut document = Document::default();
        document.objects.push(pillar.clone());
        // Another one is at another moment, and larger.
        let other = pillar.animator.as_mut().unwrap();
        (other.start, other.in_place) = (0.5, false);
        pillar.position = Vec3::new(-1.0, 0.0, -1.5);
        pillar.scale = Vec3::splat(1.3);
        document.objects.push(pillar);
        let scene = || library.scene(&document, Moves::Game);
        let draw = |renderer: &mut Renderer, settings: &str, time: f32| {
            let mut frame = Frame {
                settings: Settings::parse(settings).unwrap(),
                ..frame(renderer, time)
            };
            // They also show what was there before.
            frame.settings.switch("gi", false);
            frame.settings.switch("upscaling", false);
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        const TIMES: [f32; 2] = [0.0, 0.45];
        // Simpler meshes, which high has, bend a little differently.
        for (settings, most) in [
            ("none+sun+sky+culling+shadows", 0.1),
            ("none+sun+sky+culling+shadows+virtualshadows", 0.3),
            ("none+sun+sky+virtualizedgeometry+shadows+occlusion", 0.3),
            ("none+lights+clusters+lampshadows", 0.1),
            ("none+lights+clusters+manylights", 0.3),
            ("high", 1.5),
        ] {
            let mut renderer = Renderer::new(&gpu, scene(), picture::FORMAT, size);
            let mut before = None;
            for time in TIMES {
                let picture = draw(&mut renderer, settings, time);
                save_for_a_look(&picture, &format!("bent-{settings}-{time}"));
                let mut expected = Renderer::new(&gpu, bent(scene(), time), picture::FORMAT, size);
                let expected = draw(&mut expected, settings, time);
                save_for_a_look(&expected, &format!("bent-{settings}-{time}-expected"));
                let difference = picture.difference(&expected);
                let change = before.map_or(9.0, |before| picture.difference(&before));
                println!("{settings} {time}: {change} changed, {difference} off");
                assert!(change > 1.0, "{settings} {time}: {change}");
                assert!(difference < most, "{settings} {time}: {difference}");
                before = Some(picture);
            }
        }
        if !Live::is_possible(&gpu) {
            return;
        }
        let mut renderer = Renderer::new(&gpu, scene(), picture::FORMAT, SIZE);
        let mut live = Live::new(&gpu, &renderer).unwrap();
        for time in TIMES {
            let picture = trace(&gpu, &mut renderer, &mut live, time);
            let mut expected = Renderer::new(&gpu, bent(scene(), time), picture::FORMAT, SIZE);
            let mut expected_live = Live::new(&gpu, &expected).unwrap();
            let expected = trace(&gpu, &mut expected, &mut expected_live, time);
            save_for_a_look(&picture, &format!("bent-traced-{time}"));
            save_for_a_look(&expected, &format!("bent-traced-{time}-expected"));
            let difference = picture.difference(&expected);
            println!("path traced {time}: {difference} off");
            assert!(difference < 0.5, "path traced {time}: {difference}");
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn plants_sway_in_the_wind() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = long_shadows();
        document.objects[1].turning = 0.0;
        for index in 0..400 {
            let mut grass = Object::new(Shape::Grass);
            let (x, z) = ((index % 20) as f32 * 0.3, (index / 20) as f32 * 0.3);
            grass.position = Vec3::new(1.0 + x, 0.0, 3.5 - z);
            document.objects.push(grass);
        }
        let new = |document: &Document| fresh(&gpu, &library, document, size);
        let from = Vec3::new(3.5, 1.5, 7.0);
        let camera = Camera::new(from, from + Vec3::new(-0.3, -0.08, -1.0));
        let draw = |renderer: &mut Renderer, settings: &str, time: f32| {
            let settings = format!("none+sun+sky+culling+lod+shadows{settings}");
            let frame = Frame {
                camera,
                settings: Settings::parse(&settings).unwrap(),
                ..frame(renderer, time)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let still = draw(&mut new(&document), "", 1.0);
        document.world.weather.wind = 0.0;
        assert!(draw(&mut new(&document), "+wind", 1.0) == still);
        document.world.weather.wind = 12.0;
        for extra in ["+wind", "+wind+virtualshadows", "+wind+virtualizedgeometry"] {
            let mut renderer = new(&document);
            let mut before = draw(&mut new(&document), "", 1.0);
            for (step, time) in [1.0, 1.5, 2.0].into_iter().enumerate() {
                let moved = draw(&mut renderer, extra, time);
                save_for_a_look(&moved, &format!("wind{extra}-{step}"));
                let change = moved.difference(&before);
                let expected = draw(&mut new(&document), extra, time);
                let difference = moved.difference(&expected);
                println!("{extra} {time} in path tracer: {change} changed, {difference} off");
                assert!(change > 3.0, "{extra} {time}: {change}");
                // Coarse pages far away wait for a stronger reason to be drawn again.
                assert!(difference < 1.0, "{extra} {time}: {difference}");
                before = moved;
            }
            // Another wind bends them otherwise, also while the time stands still.
            for wind in [25.0, 0.0] {
                document.world.weather.wind = wind;
                let scene = library.scene(&document, Moves::Game);
                assert!(renderer.edit(scene, 2.0).is_ok());
                let changed = draw(&mut renderer, extra, 2.0);
                let expected = draw(&mut new(&document), extra, 2.0);
                let difference = changed.difference(&expected);
                assert!(changed.difference(&before) > 3.0, "{extra} {wind}");
                assert!(difference < 0.5, "{extra} {wind}: {difference}");
            }
            document.world.weather.wind = 12.0;
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_lens_blurs_what_is_out_of_focus() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects.truncate(1);
        document.set_lighting(&Document::default().lighting(), |_| true);
        for (index, z) in [2.2, 0.0, -9.0].into_iter().enumerate() {
            for part in 0..5 {
                let mut post = Object::new(Shape::Post);
                let x = (index as f32 - 1.0) * (4.0 - z) * 0.55
                    + (part as f32 - 2.0) * 0.02 * (4.0 - z);
                post.position = Vec3::new(x, 0.0, z);
                post.scale = Vec3::new(0.01 * (4.0 - z), 1.5, 0.01 * (4.0 - z));
                post.color = [0.9, 0.3 * index as f32, 0.1];
                document.objects.push(post);
            }
        }
        let mut renderer = Renderer::new(
            &gpu,
            library.scene(&document, Moves::Game),
            picture::FORMAT,
            size,
        );
        let from = Vec3::new(0.0, 0.9, 4.0);
        let mut look = |extra: &str, aperture: f32, focus: f32| {
            let frame = Frame {
                camera: Camera::new(from, Vec3::new(0.0, 0.7, 0.0)).with_lens(aperture, focus),
                settings: Settings::parse(&format!("none+sun+sky+culling{extra}")).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let sharp = look("", 0.03, 4.0);
        assert!(look("+depthoffield", 0.0, 4.0).difference(&sharp) < 0.1);
        // Each third of the picture has things at another distance.
        let mut errors = Vec::new();
        for (name, focus) in [("close", 1.8), ("middle", 4.0), ("far", 13.0), ("own", 0.0)] {
            let picture = look("+depthoffield", 0.03, focus);
            save_for_a_look(&picture, &format!("lens-{name}"));
            errors.push([0, 1, 2].map(|third| picture.part_difference(&sharp, third, 3)));
        }
        println!("off focus in path tracer: {errors:?}");
        for (sharp, [errors, focus]) in [
            (0, [errors[0], errors[1]]),
            (1, [errors[1], errors[0]]),
            (2, [errors[2], errors[0]]),
        ] {
            assert!(errors[sharp] < focus[sharp] * 0.5, "{sharp}");
        }
        // The middle of the picture shows what is 4 m away.
        assert!(errors[3][1] < errors[0][1] * 0.5);
    }

    /// Switches each technique in a scene that has something for all of them.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn every_technique_does_something_and_goes_away_again() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        let mut add = |shape: Shape, at: [f32; 3], change: &dyn Fn(&mut Object)| {
            let mut object = Object::new(shape);
            object.position = at.into();
            change(&mut object);
            document.objects.push(object);
        };
        // Wax, a mirror, a wall that hides a hundred balls, trees near and far, and lamps.
        add(Shape::Sphere, [1.2, 0.5, 2.0], &|ball| {
            ball.subsurface = 60.0
        });
        add(Shape::Sphere, [-1.4, 0.5, 2.0], &|ball| {
            (ball.metallic, ball.roughness) = (true, 0.05);
        });
        add(Shape::Cube, [0.0, 1.0, -3.0], &|wall| {
            wall.scale = Vec3::new(9.0, 2.5, 0.2)
        });
        for index in 0..100 {
            let at = [index as f32 * 0.08 - 4.0, 0.4, -5.0 - (index % 7) as f32];
            add(Shape::Sphere, at, &|ball| ball.scale = Vec3::splat(0.4));
        }
        for index in 0..12 {
            let at = [index as f32 * 5.0 - 27.0, 0.0, -14.0 - index as f32 * 9.0];
            add(Shape::Tree, at, &|tree| tree.sway = 1.0);
        }
        // Close enough to be drawn as clusters.
        add(Shape::Tree, [1.9, 0.0, 3.2], &|tree| {
            tree.scale = Vec3::splat(0.4);
        });
        for index in 0..5 {
            let at = [index as f32 * 1.1 - 2.2, 1.6, 1.0];
            add(Shape::Lamp, at, &|lamp| lamp.power = 1.5);
        }
        document.world.look.contrast = 1.3;
        let scene = library.scene(&document, Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let view = Camera::new(Vec3::new(0.0, 1.4, 6.5), Vec3::new(0.0, 0.8, 0.0));
        let camera = view.with_lens(0.05, 2.0);
        let mut look = |settings: Settings| {
            // From the start, or what earlier frames leave behind would count too.
            (renderer.number, renderer.previous) = (0, None);
            for step in 0..6 {
                let mut frame = Frame {
                    camera,
                    settings,
                    ..frame(&renderer, 1.0 + step as f32 * 0.03)
                };
                frame.camera.position.x += step as f32 * 0.02;
                renderer.draw(&canvas.view, &frame, None);
            }
            let triangles = triangles_drawn(&renderer, &gpu);
            (canvas.read(&gpu).unwrap(), triangles)
        };
        let base = "none+sun+lights+sky+shadows+gtao+lod+culling+film+scale50";
        let mut idle = Vec::new();
        for (name, _) in crate::settings::TECHNIQUES {
            let needed = match *name {
                "demandprobes" | "simpleleaves" => "+gi",
                "rayreflections" => "+reflections",
                "showclusters" => "+virtualizedgeometry",
                _ => "",
            };
            let [mut off, mut on] =
                [(); 2].map(|()| Settings::parse(&format!("{base}{needed}")).unwrap());
            off.switch(name, false);
            on.switch(name, true);
            let (without, fewer) = look(off);
            let (with, more) = look(on);
            for _ in 0..4 {
                look(off);
                look(on);
            }
            let again = look(off).0.difference(&without);
            let change = with.difference(&without);
            println!(
                "{name}: picture {change:.2}, triangles {fewer} to {more}, off again {again:.2}"
            );
            // What light bounced before is still known for a while.
            let kept = if needed == "+gi" { 2.0 } else { 0.7 };
            assert!(again < kept, "{name} leaves something behind: {again}");
            if change < 0.02 && fewer == more {
                idle.push(*name);
            }
        }
        // They only change what it takes to draw the same picture.
        // Nothing here has an image, or is a model that repeats its twigs.
        let quiet = [
            "clusters",
            "streaming",
            "virtualtexturing",
            "hierarchicalinstancing",
        ];
        idle.retain(|name| !quiet.contains(name));
        assert!(idle.is_empty(), "these did nothing: {idle:?}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_shutter_blurs_what_moves() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects[1].turning = 0.0;
        let mut ball = Object::new(Shape::Sphere);
        ball.scale = Vec3::splat(0.5);
        ball.position = Vec3::new(1.5, 1.0, 0.5);
        ball.circle = [0.0, 2.0];
        ball.circling = 500.0;
        document.objects.push(ball);
        let new = || fresh(&gpu, &library, &document, size);
        let draw = |renderer: &mut Renderer, extra: &str, time: f32, turn: f32| {
            let from = Vec3::new(4.5, 1.5, 0.5);
            let frame = Frame {
                camera: Camera::new(from, Vec3::new(0.0, 0.7, turn)),
                settings: Settings::parse(&format!("none+sun+sky+culling{extra}")).unwrap(),
                ..frame(renderer, time)
            };
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        let mut blurry = new();
        let start = draw(&mut blurry, "+motionblur", 1.0, 0.0);
        // Nothing moved before the first picture, or since the last.
        assert!(start.difference(&draw(&mut new(), "", 1.0, 0.0)) < 0.1);
        assert!(start.difference(&draw(&mut blurry, "+motionblur", 1.0, 0.0)) < 0.1);
        let sharp = draw(&mut new(), "", 1.04, 0.0);
        let moving = draw(&mut blurry, "+motionblur", 1.04, 0.0);
        save_for_a_look(&moving, "shutter-ball");
        let turned = draw(&mut blurry, "+motionblur", 1.04, 0.25);
        save_for_a_look(&turned, "shutter-turn");
        let expected = draw(&mut new(), "", 1.04, 0.25);
        let (ball, all) = (moving.difference(&sharp), turned.difference(&expected));
        println!("moved in path tracer: {ball} ball, {all} camera");
        assert!(ball > 1.0 && all > 1.0);
        // All light is still there.
        let light = moving.sum() as f32 / sharp.sum() as f32;
        assert!((light - 1.0).abs() < 0.02, "{light}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn contact_shadows_are_like_path_traced_ones() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document
            .objects
            .retain(|object| object.shape != Shape::Lamp);
        document.objects[1].turning = 0.0;
        // Pebbles, coins and thin plates on the floor.
        for index in 0..60 {
            let shape = [Shape::Rock, Shape::Cube, Shape::Sphere][index % 3];
            let mut object = Object::new(shape);
            object.scale = [
                Vec3::splat(0.05),
                Vec3::new(0.12, 0.02, 0.08),
                Vec3::splat(0.02),
            ][index % 3];
            let (x, z) = ((index % 10) as f32, (index / 10) as f32);
            object.position = Vec3::new(x * 0.22 - 1.0, object.scale.y * 0.5, 1.0 + z * 0.22);
            object.rotation.y = index as f32 * 37.0;
            document.objects.push(object);
        }
        // Dark, because only path tracing has light that bounces here.
        for object in &mut document.objects {
            object.color = [0.08; 3];
        }
        let mut lighting = document.lighting();
        lighting.sun_height = 25.0;
        lighting.sun_strength = 12.0;
        lighting.exposure = 4.0;
        document.set_lighting(&lighting, |_| true);
        let camera = Camera::new(Vec3::new(0.0, 0.7, 3.2), Vec3::new(0.0, 0.0, 1.4));
        let new = || fresh(&gpu, &library, &document, size);
        let looks = |settings: &str| Frame {
            camera,
            settings: Settings::parse(settings).unwrap(),
            ..frame(&new(), 0.0)
        };
        let mut renderer = new();
        let mut tracer = crate::reference::Reference::new(&gpu, &renderer).unwrap();
        tracer
            .draw(&gpu, &mut renderer, &canvas.view, &looks("none+sun"), 64)
            .unwrap();
        let expected = canvas.read(&gpu).unwrap();
        save_for_a_look(&expected, "contact-expected");
        let mut off = [0.0; 2];
        for (index, extra) in ["", "+contactshadows"].into_iter().enumerate() {
            let settings = format!("none+sun+culling+shadows{extra}");
            let mut fresh = new();
            fresh.draw(&canvas.view, &looks(&settings), None);
            let picture = canvas.read(&gpu).unwrap();
            save_for_a_look(&picture, &format!("contact{extra}"));
            // How many places are too bright, because they should be in the shadow.
            let errors = picture.coarse_error(&expected, 4);
            off[index] = errors.iter().filter(|error| **error > 15.0).count() as f32;
        }
        println!("contact shadows from the path tracer: {off:?}");
        assert!(off[1] < off[0] * 0.5, "{off:?}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn exposure_gets_used_to_the_light() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        // Everything lit this many times as brightly.
        let new = |power: f32| {
            let mut document = Document::default();
            let mut lighting = document.lighting();
            for part in [
                &mut lighting.sun_color,
                &mut lighting.zenith,
                &mut lighting.horizon,
            ] {
                *part = part.map(|part| part * power);
            }
            document.set_lighting(&lighting, |_| true);
            document
                .objects
                .retain(|object| object.shape != Shape::Lamp);
            let scene = library.scene(&document, Moves::Game);
            Renderer::new(&gpu, scene, picture::FORMAT, size)
        };
        let draw = |renderer: &mut Renderer, extra: &str| {
            let settings = format!("none+sun+sky+culling+lod+shadows{extra}");
            let frame = Frame {
                settings: Settings::parse(&settings).unwrap(),
                ..frame(renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        let average =
            |picture: &Picture| picture.sum() as f32 / (size.element_product() * 3) as f32;
        let mut last = 0.0;
        for power in [0.02, 1.0, 50.0] {
            let mut renderer = new(power);
            let [fixed, own] = ["", "+autoexposure"].map(|extra| draw(&mut renderer, extra));
            save_for_a_look(&own, &format!("exposure-{power}"));
            let [fixed, own] = [fixed, own].map(|picture| average(&picture));
            println!("light {power} in path tracer: {fixed} fixed, {own} automatic");
            assert!((25.0..200.0).contains(&own), "{power}: {own}");
            // The more light, the brighter it still looks.
            assert!(own > last, "{power}: {own}");
            last = own;
        }
        // It takes a while, but not if there is only one picture.
        let mut renderer = new(0.02);
        let settled = draw(&mut renderer, "+autoexposure");
        renderer.takes_time = true;
        assert!(draw(&mut renderer, "+autoexposure") == settled);
        let bright = new(1.0).scene;
        assert!(renderer.edit(bright, 0.0).is_ok());
        let first = average(&draw(&mut renderer, "+autoexposure"));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let later = average(&draw(&mut renderer, "+autoexposure"));
        renderer.takes_time = false;
        let end = average(&draw(&mut renderer, "+autoexposure"));
        println!("into the light in path tracer: {first}, {later}, then {end}");
        assert!(first > later + 1.0 && later > end + 1.0);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_mirror_shows_what_is_behind_the_camera() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects.remove(1);
        document.objects[0].color = [0.4, 0.38, 0.35];
        let mut add = |shape, position: [f32; 3], scale: [f32; 3], color| {
            let mut object = Object::new(shape);
            object.position = position.into();
            object.scale = scale.into();
            object.color = color;
            document.objects.push(object);
            document.objects.len() - 1
        };
        // A mirror, a plate that is less smooth, and things in front of both, which only they show.
        let mirror = add(Shape::Cube, [-1.6, 1.3, -2.0], [2.8, 2.4, 0.1], [0.9; 3]);
        let plate = add(Shape::Cube, [1.6, 1.3, -2.0], [2.8, 2.4, 0.1], [0.9; 3]);
        add(Shape::Cube, [-2.4, 0.6, 4.5], [1.2; 3], [0.8, 0.1, 0.08]);
        add(Shape::Sphere, [-0.5, 0.7, 5.0], [1.4; 3], [0.1, 0.6, 0.15]);
        add(
            Shape::Cube,
            [2.4, 1.0, 4.5],
            [0.8, 2.0, 0.8],
            [0.1, 0.25, 0.8],
        );
        add(Shape::Torus, [1.0, 0.6, 4.2], [1.2; 3], [0.9, 0.6, 0.1]);
        for (index, roughness) in [(mirror, 0.02), (plate, 0.3)] {
            (
                document.objects[index].metallic,
                document.objects[index].roughness,
            ) = (true, roughness);
        }
        let camera = Camera::new(Vec3::new(0.0, 1.5, 2.6), Vec3::new(0.0, 1.2, -2.0));
        let mut renderer = fresh(&gpu, &library, &document, size);
        let look = |renderer: &Renderer, settings: &str| Frame {
            camera,
            settings: Settings::parse(settings).unwrap(),
            ..frame(renderer, 0.0)
        };
        let usual = "none+sun+sky+lights+culling+lod+shadows+lampshadows+gtao+gi+reflections";
        let mut draw = |settings: &str, name: &str| {
            let view = look(&renderer, settings);
            renderer.draw_settled(&canvas.view, &view);
            let picture = canvas.read(&gpu).unwrap();
            save_for_a_look(&picture, name);
            picture
        };
        let without = draw(usual, "behind-without");
        let with = draw(&format!("{usual}+rayreflections"), "behind-rays");
        assert!(draw(usual, "behind-again").difference(&without) < 2.0);
        let view = look(&renderer, "none+sun+sky+lights+shadows");
        let mut reference = crate::reference::Reference::new(&gpu, &renderer).unwrap();
        reference
            .draw(&gpu, &mut renderer, &canvas.view, &view, 128)
            .unwrap();
        let traced = canvas.read(&gpu).unwrap();
        save_for_a_look(&traced, "behind-traced");
        // Without the noise of the path tracer, and only what is in the middle.
        let calm = traced.smaller(8);
        let [before, after] = [&without, &with].map(|picture| picture.smaller(8).difference(&calm));
        println!("from the path tracer: {before} without rays, {after} with them");
        assert!(after < 0.75 * before, "{before}, {after}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn rain_and_snow_stay_on_what_is_below_the_sky() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects[0].color = [0.35, 0.3, 0.25];
        document.objects[0].roughness = 0.8;
        document.objects[1].turning = 0.0;
        document.objects[1].position.x = -1.2;
        let mut add = |shape, position: [f32; 3], scale: [f32; 3], color| {
            let mut object = Object::new(shape);
            object.position = position.into();
            object.scale = scale.into();
            object.color = color;
            document.objects.push(object);
        };
        add(
            Shape::Cube,
            [0.0, 1.5, -3.5],
            [9.0, 3.0, 0.3],
            [0.5, 0.2, 0.12],
        );
        add(Shape::Sphere, [0.6, 0.5, 0.6], [1.0; 3], [0.1, 0.25, 0.5]);
        // A roof, and something below it.
        add(Shape::Cube, [2.6, 2.0, -1.2], [2.6, 0.12, 2.6], [0.4; 3]);
        add(Shape::Cube, [2.6, 0.3, -1.2], [0.6; 3], [0.5, 0.4, 0.1]);
        let camera = Camera::new(Vec3::new(0.8, 2.3, 6.0), Vec3::new(0.6, 0.7, 0.0));
        let look = |renderer: &Renderer, settings: &str| Frame {
            camera,
            settings: Settings::parse(settings).unwrap(),
            ..frame(renderer, 0.0)
        };
        let usual = "none+sun+sky+culling+lod+shadows+gtao";
        let reflecting = "none+sun+sky+culling+lod+shadows+gtao+reflections+gi+upscaling";
        let draw = |renderer: &mut Renderer, settings: &str, name: &str| {
            renderer.draw_settled(&canvas.view, &look(renderer, settings));
            let picture = canvas.read(&gpu).unwrap();
            save_for_a_look(&picture, &format!("weather-{name}"));
            picture
        };
        let mut edited = fresh(&gpu, &library, &document, size);
        let dry = draw(&mut edited, usual, "dry");
        for (name, wet, snow) in [("wet", 1.0, 0.0), ("snow", 0.0, 0.8), ("both", 0.5, 0.3)] {
            (document.world.weather.wet, document.world.weather.snow) = (wet, snow);
            let mut renderer = fresh(&gpu, &library, &document, size);
            let picture = draw(&mut renderer, usual, name);
            let scene = library.scene(&document, Moves::Game);
            assert!(edited.edit(scene, 0.0).is_ok());
            let after = draw(&mut edited, usual, "edited").difference(&picture);
            draw(&mut renderer, reflecting, &format!("{name}-reflecting"));
            let mut reference = crate::reference::Reference::new(&gpu, &renderer).unwrap();
            let view = look(&renderer, "none+sun+sky+shadows+gtao");
            reference
                .draw(&gpu, &mut renderer, &canvas.view, &view, 32)
                .unwrap();
            let traced = canvas.read(&gpu).unwrap();
            save_for_a_look(&traced, &format!("weather-{name}-traced"));
            let change = picture.difference(&dry);
            let other = picture.difference(&traced);
            println!("{name}: changes {change}, path tracer {other}, edited {after}");
            assert!(change > 3.0 && after < 0.5, "{change}, {after}");
        }
        // Drops fall into the puddles, and what moves over the ground keeps nothing away from it.
        document.world.weather = Default::default();
        document.objects.push(Object::new(Shape::Rain));
        let roof = document.objects.len() - 3;
        document.objects[roof].turning = 0.01;
        let mut renderer = fresh(&gpu, &library, &document, size);
        draw(&mut renderer, reflecting, "rain");
        let near = Frame {
            camera: Camera::new(Vec3::new(-0.9, 0.8, -1.3), Vec3::new(-1.1, 0.0, -2.9)),
            ..look(&renderer, reflecting)
        };
        renderer.draw_settled(&canvas.view, &near);
        save_for_a_look(&canvas.read(&gpu).unwrap(), "weather-rings");
        document.objects.pop();
        document.objects[roof].turning = 0.0;
        document.world.weather = Default::default();
        let scene = library.scene(&document, Moves::Game);
        assert!(edited.edit(scene, 0.0).is_ok());
        assert!(draw(&mut edited, usual, "dry-again").difference(&dry) < 0.1);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn smoke_and_fire_flow_as_volumes() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects.remove(1);
        document.objects[0].color = [0.25, 0.25, 0.25];
        let mut wall = Object::new(Shape::Cube);
        wall.scale = Vec3::new(9.0, 5.0, 0.3);
        wall.position = Vec3::new(0.0, 2.5, -2.5);
        wall.color = [0.12, 0.1, 0.1];
        document.objects.push(wall);
        let camera = Camera::new(Vec3::new(0.3, 1.8, 6.0), Vec3::new(0.0, 1.5, 0.0));
        let draw = |renderer: &mut Renderer, time: f32| {
            let settings = "none+sun+sky+lights+culling+lod+shadows+gtao";
            let frame = Frame {
                camera,
                settings: Settings::parse(settings).unwrap(),
                ..frame(renderer, time)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let clean = draw(&mut fresh(&gpu, &library, &document, size), 4.0);
        for (shape, x) in [(Shape::Smoke, -1.5), (Shape::Fire, 1.5)] {
            let mut object = Object::new(shape);
            object.position = Vec3::new(x, 0.2, 0.0);
            let mut settings = object.particle_settings().unwrap();
            settings.volume = true;
            object.particles = Some(settings);
            document.objects.push(object);
        }
        let mut renderer = fresh(&gpu, &library, &document, size);
        let picture = draw(&mut renderer, 4.0);
        save_for_a_look(&picture, "volumes");
        let change = picture.difference(&clean);
        let moved = draw(&mut renderer, 4.2).difference(&picture);
        println!("volumes change {change}, moves {moved}");
        assert!(change > 0.5 && moved > 0.1, "{change}, {moved}");
        // A board above the fire is in its way.
        let mut board = Object::new(Shape::Cube);
        board.scale = Vec3::new(1.6, 0.1, 1.6);
        board.position = Vec3::new(1.5, 1.1, 0.0);
        document.objects.push(board);
        let picture = draw(&mut fresh(&gpu, &library, &document, size), 4.0);
        save_for_a_look(&picture, "volumes-board");
        document.objects.last_mut().unwrap().position.x = 20.0;
        let free = draw(&mut fresh(&gpu, &library, &document, size), 4.0);
        let stopped = picture.difference(&free);
        println!("a board changes {stopped}");
        assert!(stopped > 1.0, "{stopped}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn smoke_dust_and_sparks_are_seen() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects.remove(1);
        document.objects[0].color = [0.25, 0.25, 0.25];
        let mut wall = Object::new(Shape::Cube);
        wall.scale = Vec3::new(9.0, 4.0, 0.3);
        wall.position = Vec3::new(0.0, 2.0, -2.5);
        wall.color = [0.12, 0.1, 0.1];
        document.objects.push(wall);
        let camera = Camera::new(Vec3::new(0.3, 1.8, 6.0), Vec3::new(0.0, 1.5, 0.0));
        let new = |document: &Document| fresh(&gpu, &library, document, size);
        let draw = |renderer: &mut Renderer, extra: &str, time: f32| {
            let settings = format!("none+sun+sky+lights+culling+lod+shadows+gtao{extra}");
            let frame = Frame {
                camera,
                settings: Settings::parse(&settings).unwrap(),
                ..frame(renderer, time)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let clean = draw(&mut new(&document), "", 2.0);
        let mut all = document.clone();
        for (shape, x) in [
            (Shape::Smoke, -2.0),
            (Shape::Dust, 0.0),
            (Shape::Sparks, 2.0),
            (Shape::Fire, 1.0),
        ] {
            let mut object = Object::new(shape);
            object.position = Vec3::new(x, 0.2, 0.0);
            if shape == Shape::Dust {
                object.position.y = 1.0;
                object.scale = Vec3::new(1.4, 2.0, 1.4);
                object.power = 8.0;
            }
            let mut one = document.clone();
            one.objects.push(object.clone());
            all.objects.push(object);
            let mut renderer = new(&one);
            let picture = draw(&mut renderer, "", 2.0);
            save_for_a_look(&picture, &format!("particles-{shape:?}"));
            let change = picture.difference(&clean);
            let moved = draw(&mut renderer, "", 2.3).difference(&picture);
            println!("{shape:?} in path tracer: {change}, moves {moved}");
            assert!(
                change > 0.01 && moved > 0.01,
                "{shape:?}: {change}, {moved}"
            );
            // Behind the wall, nobody sees it.
            let hidden = one.objects.last_mut().unwrap();
            hidden.position = Vec3::new(0.0, 1.2, -4.0);
            hidden.scale = hidden.scale.min(Vec3::ONE);
            (hidden.reach, hidden.sway) = (0.5, 0.0);
            // Its light has no shadow here, so the wall would show it.
            hidden.particles.as_mut().unwrap().light = 0.0;
            let mut without = document.clone();
            without.objects.push(Object::new(Shape::Smoke));
            without.objects.last_mut().unwrap().power = 0.0;
            assert!(draw(&mut new(&one), "", 2.0) == draw(&mut new(&without), "", 2.0));
        }
        let mut renderer = new(&all);
        let picture = draw(&mut renderer, "", 2.0);
        save_for_a_look(&picture, "particles");
        let depths = renderer.particles.as_ref().unwrap().drawn_depths(&gpu);
        assert!(depths.len() > 500 && depths.is_sorted_by(|a, b| a >= b));
        for extra in ["+virtualshadows", "+volumetrics", "+reflections"] {
            let other = draw(&mut new(&all), extra, 2.0);
            save_for_a_look(&other, &format!("particles{extra}"));
            let difference = other.difference(&picture);
            println!("particles{extra} in path tracer: {difference}");
            // Fog changes all of the picture, so there it counts how much they add to that.
            if extra == "+volumetrics" {
                let added = other.difference(&draw(&mut new(&document), extra, 2.0));
                assert!(added > 3.0, "{added}");
            } else {
                assert!(difference < 2.0, "{extra}: {difference}");
            }
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn light_gets_into_skin_and_through_leaves() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects.remove(1);
        document.objects[0].color = [0.2, 0.2, 0.2];
        // About as large as a head, with thin bars that throw sharp shadows on it.
        let mut head = Object::new(Shape::Sphere);
        head.scale = Vec3::splat(0.24);
        head.position = Vec3::new(0.0, 1.0, 0.0);
        head.color = [0.75, 0.47, 0.36];
        head.roughness = 0.5;
        document.objects.push(head);
        let place = document.objects.len() - 1;
        let sun = (library.scene(&document, Moves::Game).sky)(0.0).sun_direction;
        for number in -2..=2 {
            let mut bar = Object::new(Shape::Cube);
            bar.scale = Vec3::new(0.012, 0.012, 0.4);
            bar.position = Vec3::Y + sun * 0.3 + Vec3::X * (number as f32 * 0.04);
            document.objects.push(bar);
        }
        let hard = document.clone();
        document.objects[place].subsurface = 8.0;
        let camera = Camera::new(Vec3::new(0.0, 1.12, 0.42), Vec3::new(0.0, 1.02, 0.0));
        let new = |document: &Document| fresh(&gpu, &library, document, size);
        let draw = |renderer: &mut Renderer, extra: &str, camera: Camera| {
            let settings = format!("none+sun+sky+lights+culling+lod+shadows+gtao{extra}");
            let frame = Frame {
                camera,
                settings: Settings::parse(&settings).unwrap(),
                ..frame(renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let clean = draw(&mut new(&hard), "", camera);
        // The technique leaves everything else alone, and nothing happens without it.
        assert!(draw(&mut new(&hard), "+subsurface", camera) == clean);
        let mut skin = new(&document);
        assert!(draw(&mut skin, "", camera).difference(&clean) < 0.01);
        let soft = draw(&mut skin, "+subsurface", camera);
        save_for_a_look(&clean, "skin-hard");
        save_for_a_look(&soft, "skin");
        let sum = |picture: &Picture| {
            let mut sum = [0.0f64; 3];
            for pixel in picture.pixels() {
                for (sum, value) in sum.iter_mut().zip(pixel) {
                    *sum += f64::from(*value);
                }
            }
            sum
        };
        let change = soft.difference(&clean);
        let ([red, .., blue], [red_before, .., blue_before]) = (sum(&soft), sum(&clean));
        let (red, blue) = (red / red_before, blue / blue_before);
        println!("skin in path tracer: {change}, red {red}, blue {blue}");
        assert!(change > 0.3, "{change}");
        // Light only goes somewhere else.
        assert!((red - 1.0).abs() < 0.04 && (blue - 1.0).abs() < 0.04);
        let fog = draw(&mut skin, "+subsurface+volumetrics", camera);
        assert!(fog.difference(&draw(&mut skin, "+volumetrics", camera)) > 0.3);
        // From far away, nobody sees it.
        let far = Camera::new(Vec3::new(0.0, 1.0, 40.0), Vec3::new(0.0, 1.0, 0.0));
        let change = draw(&mut skin, "+subsurface", far).difference(&draw(&mut skin, "", far));
        assert!(change < 0.05, "{change}");

        // A leaf in front of the light is brighter if light shines through.
        let mut leaf = Document::default();
        leaf.objects.remove(1);
        let mut tree = Object::new(Shape::Tree);
        tree.scale = Vec3::splat(0.5);
        leaf.objects.push(tree);
        let sun = Camera::new(Vec3::new(0.0, 0.6, 3.0), Vec3::new(0.0, 1.4, 0.0));
        let green = draw(&mut new(&leaf), "", sun);
        leaf.objects.last_mut().unwrap().translucent = 0.0;
        let dark = draw(&mut new(&leaf), "", sun);
        save_for_a_look(&green, "leaves-through");
        save_for_a_look(&dark, "leaves-dark");
        println!("leaves in path tracer: {}", green.difference(&dark));
        assert!(green.difference(&dark) > 0.5);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn water_mirrors_and_shows_what_is_below() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let mut document = Document::default();
        document.objects.remove(1);
        document.objects[0].color = [0.6, 0.5, 0.35];
        // A beach that goes down into it, a post that stands in it and a red wall behind it.
        document.objects[0].position.y = -3.0;
        let mut beach = Object::new(Shape::Cube);
        beach.scale = Vec3::new(14.0, 1.0, 9.0);
        beach.position = Vec3::new(0.0, -1.0, -1.5);
        beach.rotation.x = -12.0;
        beach.color = [0.6, 0.5, 0.35];
        let mut post = Object::new(Shape::Cube);
        post.scale = Vec3::new(0.3, 4.0, 0.3);
        post.position = Vec3::new(-1.2, 0.0, -0.5);
        post.color = [0.8, 0.8, 0.8];
        let mut wall = Object::new(Shape::Cube);
        wall.scale = Vec3::new(5.0, 6.0, 0.4);
        wall.position = Vec3::new(2.0, -0.5, -6.0);
        wall.color = [0.7, 0.05, 0.03];
        document.objects.extend([beach, post, wall]);
        let without = document.clone();
        let mut water = Object::new(Shape::Water);
        water.scale = Vec3::new(30.0, 1.0, 30.0);
        water.position = Vec3::ZERO;
        document.objects.push(water);
        let last = document.objects.len() - 1;

        let camera = Camera::new(Vec3::new(0.0, 1.6, 7.0), Vec3::new(0.0, 0.2, 0.0));
        let new = |document: &Document| fresh(&gpu, &library, document, size);
        let draw_at = |renderer: &mut Renderer, extra: &str, time: f32, camera: Camera| {
            let settings = format!("none+sun+sky+culling+lod+shadows+gtao{extra}");
            let frame = Frame {
                camera,
                settings: Settings::parse(&settings).unwrap(),
                ..frame(renderer, time)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let draw = |renderer: &mut Renderer, extra: &str| draw_at(renderer, extra, 0.0, camera);
        let clean = draw(&mut new(&without), "");
        let mut waves = new(&document);
        let picture = draw(&mut waves, "");
        let later = draw_at(&mut waves, "", 0.7, camera);
        save_for_a_look(&clean, "water-without");
        save_for_a_look(&picture, "water");
        let mut calm = document.clone();
        calm.objects[last].sway = 0.0;
        let mut calm = new(&calm);
        let mirror = draw(&mut calm, "");
        let mirror_later = draw_at(&mut calm, "", 0.7, camera);
        save_for_a_look(&mirror, "water-calm");
        let change = picture.difference(&clean);
        let moved = later.difference(&picture);
        println!("water in path tracer: {change}, waves {moved}");
        assert!(change > 5.0, "{change}");
        assert!(moved > 0.5, "{moved}");
        assert!(mirror_later.difference(&mirror) < 0.1);
        let air = draw(&mut new(&document), "+volumetrics");
        save_for_a_look(&air, "water-in-fog");
        for extra in [
            "+occlusion",
            "+virtualizedgeometry",
            "+virtualshadows",
            "+reflections",
        ] {
            let other = draw(&mut new(&document), extra);
            save_for_a_look(&other, &format!("water{extra}"));
            let difference = other.difference(&picture);
            println!("water with{extra} in path tracer: {difference}");
            assert!(difference < 2.0, "{extra}: {difference}");
        }
        let low = Camera::new(Vec3::new(0.0, -0.4, -2.0), Vec3::new(0.0, 0.3, -6.0));
        save_for_a_look(&draw_at(&mut waves, "", 0.0, low), "water-from-below");

        // Adding, changing and removing it.
        let mut edited = new(&without);
        draw(&mut edited, "");
        for (document, wanted) in [(&document, &picture), (&without, &clean)] {
            let _ = edited.edit(library.scene(document, Moves::Game), 0.0);
            assert!(draw(&mut edited, "").difference(wanted) < 0.5);
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn decals_are_put_on_surfaces() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let mut library = Library::new();
        // A sign with a hole, and transparent corners.
        let file = std::env::temp_dir().join(format!("maximus-sign-{}.png", std::process::id()));
        let sign = image::RgbaImage::from_fn(128, 128, |x, y| {
            let far = (x as f32 - 63.5).hypot(y as f32 - 63.5);
            let arrow = x.abs_diff(64) < 8 && y > 40 || y < 48 && x.abs_diff(64) < y.max(20) - 20;
            let color = if arrow {
                [240, 240, 240]
            } else {
                [190, 20, 15]
            };
            let [r, g, b] = color;
            image::Rgba([r, g, b, if far < 62.0 { 255 } else { 0 }])
        });
        sign.save(&file).unwrap();
        library.load_image(&file).unwrap();
        std::fs::remove_file(&file).unwrap();

        let mut document = Document::default();
        document.objects[1].turning = 0.0;
        document.objects[1].rotation = Vec3::ZERO;
        document.objects[1].metallic = true;
        let mut wall = Object::new(Shape::Cube);
        wall.scale = Vec3::new(8.0, 3.0, 0.3);
        wall.position = Vec3::new(0.0, 1.5, -2.0);
        let mut ball = Object::new(Shape::Sphere);
        ball.position = Vec3::new(1.6, 0.5, 0.3);
        document.objects.extend([wall, ball]);
        let without = document.clone();
        document.images.push(Arc::new(ImageAsset {
            id: 1,
            name: "sign".into(),
            file: file.clone(),
            folder: None,
        }));
        let mut graph = Graph::default();
        let node = graph.add(Kind::TextureSample, [0.0; 2]).unwrap();
        graph.set(node, "image", Value::Number(1.0)).unwrap();
        graph.connect(node, "rgb", 1, "base_color").unwrap();
        graph.connect(node, "a", 1, "opacity_mask").unwrap();
        graph.blend = Blend::Masked;
        document.materials.push(Arc::new(MaterialAsset {
            id: 1,
            name: String::new(),
            source: Source::Nodes { graph, draft: None },
            folder: None,
            shared: false,
        }));
        let mut decal = |place: Vec3, normal: Vec3, size: f32, material: Option<u32>| {
            let mut decal = Object::new(Shape::Decal);
            decal.position = place;
            decal.scale = Vec3::new(size, 0.6, size);
            decal.lie_on(normal);
            decal.material = material;
            document.objects.push(decal);
        };
        decal(Vec3::new(-1.6, 1.4, -1.85), Vec3::Z, 1.2, Some(1));
        decal(Vec3::new(1.6, 0.6, 1.25), Vec3::Z, 0.7, Some(1));
        decal(Vec3::new(-1.6, 0.0, 0.8), Vec3::Y, 1.4, None);
        decal(Vec3::new(0.0, 0.5, 0.5), Vec3::Z, 0.8, None);
        // Behind the wall, so nobody sees it.
        decal(Vec3::new(1.0, 1.4, -2.15), -Vec3::Z, 1.2, Some(1));

        let camera = Camera::new(Vec3::new(0.5, 1.9, 4.5), Vec3::new(0.0, 0.8, 0.0));
        let new = |document: &Document| fresh(&gpu, &library, document, size);
        let draw = |renderer: &mut Renderer, extra: &str| {
            let settings = format!("none+sun+sky+culling+lod+shadows+gtao{extra}");
            let frame = Frame {
                camera,
                settings: Settings::parse(&settings).unwrap(),
                ..frame(renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let clean = draw(&mut new(&without), "");
        let picture = draw(&mut new(&document), "");
        save_for_a_look(&picture, "decals");
        save_for_a_look(&clean, "decals-without");
        let change = picture.difference(&clean);
        println!("decals in path tracer: {change}");
        assert!(change > 5.0, "{change}");
        for extra in ["+occlusion", "+virtualizedgeometry"] {
            let other = draw(&mut new(&document), extra);
            assert!(other.difference(&picture) < 1.0, "{extra}");
        }
        // Adding, moving and removing them.
        let mut edited = new(&without);
        draw(&mut edited, "");
        let mut moved = document.clone();
        let first = (document.objects.iter())
            .position(|object| object.shape == Shape::Decal)
            .unwrap();
        moved.objects[first].position.x += 1.0;
        for (index, document) in [&document, &moved, &without].into_iter().enumerate() {
            let scene = library.scene(document, Moves::Game);
            assert!(edited.edit(scene, 0.0).is_ok());
            let difference = draw(&mut edited, "").difference(&draw(&mut new(document), ""));
            assert!(difference < 0.1, "{index}: {difference}");
        }
        assert!(new(&moved).scene.decals.len() == 5);
        let settings = Settings::parse("none+sun+sky+culling+lod+shadows+gtao").unwrap();
        let small = Canvas::new(&gpu, size / 2);
        let draw_small = |renderer: &mut Renderer| {
            let frame = Frame {
                camera,
                settings,
                ..frame(renderer, 0.0)
            };
            renderer.draw_settled(&small.view, &frame);
        };
        // In a larger picture, and in another one in between, as for a camera.
        let mut resized = new(&document);
        resized.resize(size / 2);
        draw_small(&mut resized);
        resized.resize(size);
        let mut side = resized.side(size / 2, settings);
        resized.swap(&mut side);
        draw_small(&mut resized);
        resized.swap(&mut side);
        assert!(draw(&mut resized, "").difference(&picture) < 0.1);
        // One that turns while the scene plays.
        document.objects[first].turning = 90.0;
        let mut turning = new(&document);
        let still = draw(&mut turning, "");
        let later = Frame {
            camera,
            settings,
            ..frame(&turning, 1.0)
        };
        turning.draw_settled(&canvas.view, &later);
        assert!(canvas.read(&gpu).unwrap().difference(&still) > 1.0);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn light_shines_through_fog_and_clouds() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 4;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let look = |name: &str, change: &dyn Fn(&mut Lighting), camera: Camera, on: bool| {
            let mut document = long_shadows();
            let mut lighting = Lighting {
                physical_sky: true,
                sun_height: 30.0,
                sun_direction: 150.0,
                fog: 0.0,
                exposure: 0.35,
                ..document.lighting()
            };
            change(&mut lighting);
            document.objects.retain(|object| object.shape != Shape::Sun);
            document.objects.retain(|object| object.shape != Shape::Sky);
            document.set_lighting(&lighting, |_| true);
            let scene = library.scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            let mut frame = Frame {
                camera,
                settings: Settings::parse("none+sun+lights+shadows+sky+lampshadows").unwrap(),
                ..frame(&renderer, 0.0)
            };
            frame.settings.switch("volumetrics", on);
            renderer.draw_settled(&canvas.view, &frame);
            let picture = canvas.read(&gpu).unwrap();
            save_for_a_look(&picture, &format!("air-{name}"));
            picture
        };
        let level = Camera::new(Vec3::new(0.0, 1.8, 6.0), Vec3::new(0.0, 3.0, -5.0));
        let up = Camera::new(Vec3::new(6.0, 1.8, 12.0), Vec3::new(8.0, 5.0, -5.0));
        // Without fog and clouds, it changes nothing.
        let plain = look("plain", &|_| {}, level, false);
        let clear = look("clear", &|_| {}, level, true);
        let difference = plain.difference(&clear);
        println!("clear air in path tracer: {difference}");
        assert!(difference < 0.1, "{difference}");
        let even = look("even", &|light| light.fog = 0.03, level, false);
        let shining = look("fog", &|light| light.fog = 0.03, level, true);
        assert!(shining.difference(&even) > 5.0);
        let low = |light: &mut Lighting| {
            light.fog = 0.08;
            light.weather.fog_height = 1.5;
        };
        look("low", &low, level, true);
        let night = |light: &mut Lighting| {
            light.sun_height = -8.0;
            light.exposure = 1.0;
            light.sky_strength = 0.02;
            light.fog = 0.05;
        };
        look("night", &night, level, true);
        let mut before = look("none", &|_| {}, up, true);
        for (name, clouds) in [("few", 0.4), ("many", 0.7), ("all", 1.0)] {
            let change = |light: &mut Lighting| light.weather.clouds = clouds;
            let cloudy = look(name, &change, up, true);
            assert!(cloudy.difference(&before) > 5.0, "{name}");
            before = cloudy;
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_volume_does_what_the_world_tab_does() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let canvas = Canvas::new(&gpu, SIZE * 2);
        let library = Library::new();
        let camera = Camera::new(Vec3::new(0.0, 1.8, 6.0), Vec3::new(0.0, 1.0, -5.0));
        let draw = |document: &Document| {
            let scene = library.scene(document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE * 2);
            let frame = Frame {
                camera,
                settings: Settings::parse("none+sun+sky+film").unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let plain = long_shadows();
        let look = crate::sky::LOOKS[2].1;
        let mut world = plain.clone();
        (world.world.fog, world.world.exposure, world.world.look) = (0.05, 0.6, look);
        let mut volume = Object::new(Shape::Volume);
        volume.position = camera.position;
        let settings = volume.volume.as_mut().unwrap();
        (settings.fog, settings.exposure, settings.look) = (Some(0.05), Some(0.6), Some(look));
        let mut inside = plain.clone();
        inside.objects.push(volume.clone());
        // Far enough away that not even its soft edge reaches the camera.
        volume.position.x += 50.0;
        let mut outside = plain.clone();
        outside.objects.push(volume);
        let [plain, world, inside, outside] = [&plain, &world, &inside, &outside].map(draw);
        assert!(world.difference(&plain) > 5.0);
        assert!(inside.difference(&world) < 0.1);
        assert!(outside.difference(&plain) < 0.1);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_terrain_looks_the_same_path_traced() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 2;
        let canvas = Canvas::new(&gpu, size);
        let mut document = Document::default();
        document
            .objects
            .retain(|object| object.shape != Shape::Cube);
        let mut terrain = Object::new(Shape::Terrain);
        terrain.terrain = Some(crate::terrain::Terrain::default().into());
        document.objects.push(terrain);
        let last = document.objects.len() - 1;
        document
            .materials
            .push(Arc::new(crate::materials::MaterialAsset {
                id: 1,
                name: "Landscape".into(),
                source: crate::materials::Source::Nodes {
                    graph: crate::terrain::Terrain::material(),
                    draft: None,
                },
                folder: None,
                shared: false,
            }));
        document.objects[last].material = Some(1);
        let scene = Library::new().scene(&document, Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let camera = Camera::new(Vec3::new(0.0, 30.0, 200.0), Vec3::new(-60.0, 20.0, 0.0));
        let frame = Frame {
            camera,
            settings: Settings::parse("none+sun+shadows+culling+lod").unwrap(),
            ..frame(&renderer, 0.0)
        };
        renderer.draw_settled(&canvas.view, &frame);
        let drawn = canvas.read(&gpu).unwrap();
        save_for_a_look(&drawn, "terrain");
        let mut reference = crate::reference::Reference::new(&gpu, &renderer).unwrap();
        reference
            .draw(&gpu, &mut renderer, &canvas.view, &frame, 64)
            .unwrap();
        let traced = canvas.read(&gpu).unwrap();
        save_for_a_look(&traced, "terrain-traced");
        let difference = drawn.difference(&traced);
        println!("terrain in path tracer: {difference}");
        assert!(difference < 4.0, "{difference}");
    }

    /// A tall post of its own color in each direction, a lamp, and a camera between them.
    fn posts() -> Document {
        let mut document = Document::default();
        document
            .objects
            .retain(|object| object.shape != Shape::Cube);
        let colors = [[0.8, 0.05, 0.05], [0.05, 0.6, 0.05], [0.05, 0.05, 0.8]];
        for (color, place) in colors.into_iter().zip([Vec3::NEG_Z, Vec3::X, Vec3::NEG_X]) {
            let mut post = Object::new(Shape::Cube);
            post.scale = Vec3::new(1.0, 9.0, 1.0);
            post.position = place * 9.0 + Vec3::Y * 4.5;
            post.color = color;
            document.objects.push(post);
        }
        let mut lamp = Object::new(Shape::Lamp);
        lamp.position = Vec3::new(1.0, 4.0, -6.0);
        document.objects.push(lamp);
        document
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn upright_lines_stay_upright_in_realtime_and_path_traced() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let scene = Library::new().scene(&posts(), Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let camera = Camera::new(Vec3::Y * 1.6, Vec3::new(2.5, 5.0, -9.0));
        // How far the left edge of the red post moves between two lines of pixels.
        let lean = |picture: &picture::Picture| {
            let width = size.x as usize;
            let edge = |line: u32| {
                let line = &picture.pixels()[(size.y * line / 8) as usize * width..][..width];
                let red = |[red, green, _]: &[u8; 3]| *red > 40 && *red > green.saturating_mul(2);
                line.iter().position(red).expect("the post is seen") as i32
            };
            (edge(2) - edge(5)).abs()
        };
        let usual = Frame {
            camera,
            settings: Settings::parse("none+sun+lights+sky+shadows+culling+clusters+gtao").unwrap(),
            ..frame(&renderer, 0.0)
        };
        let straight = Frame {
            camera: camera.with_straight_lines(true),
            ..usual
        };
        renderer.draw(&canvas.view, &usual, None);
        let leaning = canvas.read(&gpu).unwrap();
        save_for_a_look(&leaning, "leaning");
        assert!(lean(&leaning) > 4, "{}", lean(&leaning));
        renderer.draw(&canvas.view, &straight, None);
        let drawn = canvas.read(&gpu).unwrap();
        save_for_a_look(&drawn, "straight");
        assert!(lean(&drawn) <= 1);
        // The lamps are found in the same way with and without blocks.
        let plain = Frame {
            settings: Settings::parse("none+sun+lights+sky+shadows+gtao").unwrap(),
            ..straight
        };
        renderer.draw(&canvas.view, &plain, None);
        assert!(canvas.read(&gpu).unwrap().largest_difference(&drawn) <= 1);
        let mut reference = crate::reference::Reference::new(&gpu, &renderer).unwrap();
        reference
            .draw(&gpu, &mut renderer, &canvas.view, &straight, 64)
            .unwrap();
        let traced = canvas.read(&gpu).unwrap();
        save_for_a_look(&traced, "straight-traced");
        assert!(lean(&traced) <= 1);
        let difference = drawn.difference(&traced);
        println!("upright lines: {difference}");
        assert!(difference < 12.0, "{difference}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_panorama_shows_what_is_on_every_side() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = UVec2::new(SIZE.x, SIZE.x / 2);
        let canvas = Canvas::new(&gpu, size);
        let scene = Library::new().scene(&posts(), Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let camera = Camera::new(Vec3::Y * 1.6, Vec3::new(0.0, 4.0, -9.0)).with_panorama(true);
        let frame = Frame {
            camera,
            settings: Settings::parse("none+sun+lights+sky").unwrap(),
            ..frame(&renderer, 0.0)
        };
        let mut reference = crate::reference::Reference::new(&gpu, &renderer).unwrap();
        reference
            .draw(&gpu, &mut renderer, &canvas.view, &frame, 64)
            .unwrap();
        let drawn = canvas.read(&gpu).unwrap();
        save_for_a_look(&drawn, "panorama");
        // In front is the middle, and left and right are a quarter of the picture away. All of it is
        // level, whichever way the camera looks up.
        let line = &drawn.pixels()[(size.y / 2 - 4) as usize * size.x as usize..];
        for (part, color) in [(0.5, 0), (0.75, 1), (0.25, 2)] {
            let pixel = line[(size.x as f32 * part) as usize];
            let strongest = (0..3).max_by_key(|&index| pixel[index]);
            assert_eq!(strongest, Some(color), "{pixel:?}");
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn path_tracing_is_as_sharp_far_from_the_middle_of_the_world() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let canvas = Canvas::new(&gpu, SIZE);
        let traced = |away: Vec3| {
            let mut document = Document::default();
            for object in &mut document.objects {
                object.position += away;
            }
            let scene = Library::new().scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            // A long lens has pixels as small as those of a large window.
            let camera = Camera::new(Vec3::new(3.0, 2.5, 5.0) + away, away).with_slope(0.12);
            let frame = Frame {
                camera,
                settings: Settings::parse("none+sun").unwrap(),
                ..frame(&renderer, 0.0)
            };
            let mut reference = crate::reference::Reference::new(&gpu, &renderer).unwrap();
            reference
                .draw(&gpu, &mut renderer, &canvas.view, &frame, 32)
                .unwrap();
            canvas.read(&gpu).unwrap()
        };
        let near = traced(Vec3::ZERO);
        let far = traced(Vec3::new(8192.0, 0.0, 8192.0));
        save_for_a_look(&near, "traced-near");
        save_for_a_look(&far, "traced-far");
        let difference = near.difference(&far);
        println!("far from the middle of the world: {difference}");
        assert!(difference < 1.0, "{difference}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn low_light_shows_no_triangles_when_path_traced() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let canvas = Canvas::new(&gpu, SIZE);
        let traced = |rings: u32| {
            let mut document = Document::default();
            document
                .objects
                .retain(|object| object.shape != Shape::Cube);
            let mut ball = Object::new(Shape::Sphere);
            ball.position = Vec3::Y * 5.0;
            document.objects.push(ball);
            let mut scene = Library::new().scene(&document, Moves::Game);
            let ball = crate::mesh::sphere(32);
            let mut balls = scene
                .meshes
                .iter_mut()
                .filter(|mesh| mesh.indices == ball.indices)
                .peekable();
            assert!(balls.peek().is_some());
            for mesh in balls {
                *mesh = Arc::new(crate::mesh::sphere(rings));
            }
            let sun = (scene.sky)(0.0).sun_direction;
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            // Straight at where the light ends, and too close to see the outline.
            let side = sun.any_orthonormal_vector();
            let middle = Vec3::Y * 5.0;
            let camera = Camera::new(middle + side * 3.0, middle).with_slope(0.15);
            let frame = Frame {
                camera,
                settings: Settings::parse("none+sun").unwrap(),
                ..frame(&renderer, 0.0)
            };
            let mut reference = crate::reference::Reference::new(&gpu, &renderer).unwrap();
            reference
                .draw(&gpu, &mut renderer, &canvas.view, &frame, 64)
                .unwrap();
            canvas.read(&gpu).unwrap()
        };
        let coarse = traced(12);
        let fine = traced(128);
        save_for_a_look(&coarse, "ball-coarse");
        save_for_a_look(&fine, "ball-fine");
        let difference = coarse.difference(&fine);
        println!("triangles in low light: {difference}");
        assert!(difference < 1.0, "{difference}");
    }

    /// Posts and trees up to 300 m away, and a spinning cube.
    fn long_shadows() -> Document {
        let mut document = Document::default();
        document.objects[0].scale = Vec3::new(700.0, 1.0, 700.0);
        document.objects[1].turning = 90.0;
        document.objects[1].scale = Vec3::new(1.5, 1.0, 0.5);
        for index in 0..40 {
            let shape = [Shape::Post, Shape::Tree, Shape::Cube][index % 3];
            let mut object = Object::new(shape);
            let far = 1.15f32.powi(index as i32) * 1.2;
            let side = if index % 2 == 0 { -0.35 } else { 0.35 };
            object.position = Vec3::new(side * far, 0.5, -far);
            object.scale = Vec3::splat(1.0 + far / 40.0);
            object.position.y *= object.scale.y;
            document.objects.push(object);
        }
        document
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn virtual_shadows_are_sharp_far_away() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 3;
        let canvas = Canvas::new(&gpu, size);
        let library = Library::new();
        let scene = |document: &Document| library.scene(document, Moves::Game);
        let new = |document: &Document| Renderer::new(&gpu, scene(document), picture::FORMAT, size);
        // Through a long lens, at a tree 210 m away.
        let far_away = Camera::new(Vec3::new(0.0, 30.0, 0.0), Vec3::new(70.0, 1.0, -211.0));
        let far_away = far_away.with_slope(0.06);
        let shown = |renderer: &Renderer, settings: &str, time: f32, camera: Camera| Frame {
            camera,
            settings: Settings::parse(settings).unwrap(),
            ..frame(renderer, time)
        };
        let document = long_shadows();
        let mut renderer = new(&document);
        let mut look = |settings: &str| {
            let frame = shown(&renderer, settings, 0.0, far_away);
            renderer.draw_settled(&canvas.view, &frame);
            canvas.read(&gpu).unwrap()
        };
        let maps = look("none+sun+lod+culling+shadows");
        let on = "none+sun+lod+culling+shadows+virtualshadows";
        let pages = look(on);
        save_for_a_look(&maps, "shadows-maps");
        save_for_a_look(&pages, "shadows-virtual");
        if Live::is_possible(&gpu) {
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let paths = PathSettings {
                samples: 64,
                denoise: false,
                bounces: 0,
                ..PathSettings::default()
            };
            let mut frame = shown(&renderer, "none+sun", 0.0, far_away);
            frame.settings = frame.settings.path_traced();
            for _ in 0..1000 {
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                let (done, all) = live.samples();
                if done >= all {
                    break;
                }
            }
            let expected = canvas.read(&gpu).unwrap();
            save_for_a_look(&expected, "shadows-traced");
            let far = [&maps, &pages].map(|picture| picture.difference(&expected));
            println!("from the path tracer: maps {}, virtual {}", far[0], far[1]);
            assert!(far[1] < far[0]);
        }

        // Pages that are kept show the same as new ones, whatever moved or changed.
        let mut edited = document.clone();
        edited.objects.remove(5);
        edited.objects[6].position.x += 1.0;
        for (step, (document, time, aside)) in [
            (&document, 0.0, 0.0),
            (&document, 0.4, 0.0),
            (&document, 0.4, 3.0),
            (&edited, 0.4, 3.0),
            // Far away, and back after something moved.
            (&edited, 1.0, 90.0),
            (&edited, 1.0, 3.0),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(renderer.edit(scene(document), time).is_ok());
            let from = Vec3::new(aside, 3.0, 5.0);
            let camera = Camera::new(from, from + Vec3::new(0.0, -0.12, -1.0));
            let frame = shown(&renderer, on, time, camera);
            renderer.draw_settled(&canvas.view, &frame);
            let kept = canvas.read(&gpu).unwrap();
            new(document).draw_settled(&canvas.view, &frame);
            let difference = canvas.read(&gpu).unwrap().difference(&kept);
            save_for_a_look(&kept, &format!("shadows-step-{step}"));
            println!("step {step}: {difference}");
            assert!(difference < 1.0, "step {step}: {difference}");
        }
    }

    /// A long row of large balls, each with a shape of its own.
    fn row_of_balls() -> Scene {
        let mut scene = crate::scenes::by_name("demo").unwrap();
        let plane = scene.objects.iter().position(|object| object.mesh == 1);
        let ground = scene.objects.swap_remove(plane.unwrap());
        scene.objects = vec![ground];
        let paint = scene.material(crate::scene::Material::plain([0.7, 0.4, 0.2], 0.6));
        for number in 0..60 {
            let bumps = 3.0 + number as f32 * 0.3;
            let mesh = scene.mesh(crate::mesh::bumpy_sphere(70, |d| {
                1.0 + 0.1 * (d.x * bumps).sin() * (d.y * bumps).cos()
            }));
            let side = if number % 2 == 0 { -1.6 } else { 1.6 };
            let place = Vec3::new(side, 1.2, -4.0 * number as f32);
            scene.add(mesh, paint, Mat4::from_translation(place));
        }
        scene
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn streamed_meshes_look_like_whole_ones() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let canvas = Canvas::new(&gpu, SIZE);
        let [mut whole, mut streamed] =
            [0; 2].map(|_| Renderer::new(&gpu, row_of_balls(), picture::FORMAT, SIZE));
        let everything = whole.data().mesh_memory();
        assert!(streamed.keep(Keeping::Near) && !streamed.keep(Keeping::Near));
        let memory = streamed.data().mesh_memory();
        println!("memory in path tracer: {everything}, streamed {memory}");
        assert!(memory < everything * 7 / 10);
        let draw_with = |renderer: &mut Renderer, z: f32, gi: bool, flat: bool| {
            let from = Vec3::new(0.0, 1.6, z);
            let mut frame = Frame {
                camera: Camera::new(from, from + Vec3::new(0.0, -0.05, -1.0)),
                ..frame(renderer, 0.0)
            };
            frame.settings.switch("upscaling", false);
            frame.settings.switch("gi", gi);
            frame.settings.switch("streaming", true);
            frame.settings.switch("impostors", flat);
            if gpu_traces(&gpu) {
                frame.settings.switch("manylights", true);
            }
            renderer.number = 0;
            renderer.previous = None;
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        // Balls that were never close enough to need details have no impostor while they are streamed.
        let draw = |renderer: &mut Renderer, z: f32, gi: bool| draw_with(renderer, z, gi, false);
        let mut seen = std::collections::HashSet::new();
        // Past every ball, and back to the first. By then, others need its place.
        for step in 0..=60 {
            let z = if step == 60 {
                5.0
            } else {
                5.0 - 4.0 * step as f32
            };
            if step % 15 != 0 {
                draw(&mut streamed, z, false);
                continue;
            }
            let [expected, found] =
                [&mut whole, &mut streamed].map(|renderer| draw(renderer, z, false));
            let difference = expected.difference(&found);
            let meshes = streamed.data().meshes.iter().enumerate();
            // Those with more than the simplest version, which all start with.
            let is_detailed = meshes
                .filter(|(_, mesh)| mesh.finest + 1 < mesh.lods.len())
                .map(|(mesh, _)| mesh);
            let is_detailed: Vec<_> = is_detailed.collect();
            println!(
                "{z} in path tracer: {difference}, detailed: {}",
                is_detailed.len()
            );
            seen.extend(is_detailed.iter().copied());
            assert!(difference < 0.5, "at {z}: {difference}");
            assert!(is_detailed.len() < 55, "at {z}: {}", is_detailed.len());
        }
        assert!(seen.len() > 30, "{}", seen.len());
        assert!(streamed.keep(Keeping::Everything));
        assert!(draw(&mut streamed, 5.0, false) == draw(&mut whole, 5.0, false));
        // Now that all are whole, both have the same impostors.
        let [expected, found] = [&mut whole, &mut streamed].map(|renderer| {
            let picture = draw_with(renderer, 5.0, false, true);
            let impostors = renderer.shared.impostors.as_ref().unwrap();
            (picture, impostors.count(&gpu))
        });
        println!("impostors: {}, after streaming {}", expected.1, found.1);
        assert!(found.1 > 0 && found.1 == expected.1);
        assert!(found.0.difference(&expected.0) < 0.5);
        // Bounced light reads what its rays hit from the meshes.
        let [expected, found] =
            [&mut whole, &mut streamed].map(|renderer| draw(renderer, 5.0, true));
        let difference = expected.difference(&found);
        println!("with bounced light after streaming in path tracer: {difference}");
        assert!(difference < 0.5, "{difference}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn trees_of_copies_look_like_whole_ones() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let size = SIZE * 2;
        let canvas = Canvas::new(&gpu, size);
        let mut scene = crate::scenes::by_name("demo").unwrap();
        let plane = scene.objects.iter().position(|object| object.mesh == 1);
        let ground = scene.objects.swap_remove(plane.unwrap());
        scene.objects = vec![ground];
        let leaves = scene.material(crate::scene::Material::plain([0.1, 0.5, 0.1], 0.6));
        let glass = scene.material(crate::scene::Material {
            see_through: true,
            ..crate::scene::Material::plain([0.9; 3], 0.1)
        });
        let crowns =
            [(3, 120), (4, 200), (3, 130)].map(|(twigs, copies)| repeating_crown(twigs, copies));
        let crowns = crowns.map(|crown| scene.mesh(crown.with_lods()));
        for number in 0..24 {
            let place = Vec3::new(
                (number % 6) as f32 * 7.0 - 17.0,
                0.5,
                (number / 6) as f32 * -9.0,
            );
            let turn = glam::Quat::from_rotation_y(number as f32);
            let place = Mat4::from_rotation_translation(turn, place);
            scene.add(crowns[number % 2], leaves, place).sway = 0.3;
        }
        // What is see-through stays one mesh.
        scene.add(
            crowns[2],
            glass,
            Mat4::from_translation(Vec3::new(-4.5, 0.5, 0.0)),
        );
        let far = scene.clone();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let mut look = |settings: &str| {
            renderer.previous = None;
            renderer.number = 0;
            let frame = Frame {
                camera: Camera::new(Vec3::new(-3.0, 2.0, 4.0), Vec3::new(-2.0, 1.8, 0.0)),
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.keep(Keeping::of(&frame.settings));
            // Occlusion culling looks at the frame before.
            for _ in 0..2 {
                renderer.draw(&canvas.view, &frame, None);
            }
            let memory = renderer.data().mesh_memory();
            let counts = renderer.shared.visibility.counts(&gpu);
            (canvas.read(&gpu).unwrap(), memory, counts)
        };
        let base = "none+sun+sky+lights+lampshadows+shadows+culling+scale100";
        for more in [
            "",
            "+lod",
            "+lod+occlusion",
            "+lod+wind",
            "+lod+virtualshadows",
            "+lod+gi",
        ] {
            let more = match more {
                "+lod+gi" if !gpu_traces(&gpu) => continue,
                more => more,
            };
            let (whole, all, whole_counts) = look(&format!("{base}{more}"));
            let (copies, once, counts) = look(&format!("{base}{more}+hierarchicalinstancing"));
            let difference = whole.difference(&copies);
            println!(
                "path tracer {more}: {difference}, {all} to {once}, {whole_counts:?} {counts:?}"
            );
            save_for_a_look(&whole, &format!("copies{more}-without"));
            save_for_a_look(&copies, &format!("copies{more}-with"));
            assert!(once * 3 < all * 2, "{all} to {once}");
            assert_eq!(whole_counts[0], counts[0]);
            assert!(difference < 1.0, "{more}: {difference}");
        }
        let repeated = |mesh: &crate::scene_data::MeshRange| mesh.repeated.is_some();
        assert_eq!(
            renderer
                .data()
                .meshes
                .iter()
                .filter(|mesh| repeated(mesh))
                .count(),
            2
        );

        // Flat pictures are taken once, so each needs a renderer that has none.
        let [whole, copies] = ["", "+hierarchicalinstancing"].map(|more| {
            let mut renderer = Renderer::new(&gpu, far.clone(), picture::FORMAT, size);
            let settings = format!("none+sun+sky+lod+culling+impostors+scale100{more}");
            let frame = Frame {
                camera: Camera::new(Vec3::new(0.0, 30.0, 130.0), Vec3::ZERO),
                settings: Settings::parse(&settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            renderer.keep(Keeping::of(&frame.settings));
            renderer.draw(&canvas.view, &frame, None);
            let count = renderer
                .shared
                .impostors
                .as_ref()
                .map(|flat| flat.count(&gpu));
            assert!(count >= Some(24), "{count:?}");
            canvas.read(&gpu).unwrap()
        });
        let difference = whole.difference(&copies);
        println!("path tracer flat: {difference}");
        assert!(difference < 0.2, "{difference}");
    }

    fn gpu_traces(gpu: &Gpu) -> bool {
        World::is_possible(&gpu.device)
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn too_little_room_for_clusters_leaves_no_holes() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let canvas = Canvas::new(&gpu, SIZE);
        // Enough for a coarser picture, and too little for any.
        for room in [200_000, 100] {
            let scene = crate::scenes::by_name("outdoor").unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut frame = frame(&renderer, 0.0);
            frame.settings.switch("gi", false);
            frame.settings.switch("upscaling", false);
            renderer.draw(&canvas.view, &frame, None);
            let whole = canvas.read(&gpu).unwrap();
            frame.settings.switch("virtualizedgeometry", true);
            renderer.prepare_clusters();
            let virtualized = renderer.shared.virtualized.as_mut().unwrap();
            virtualized.limit(room);
            let mut last = None;
            for _ in 0..30 {
                renderer.number = 0;
                renderer.draw(&canvas.view, &frame, None);
                last = Some(canvas.read(&gpu).unwrap());
            }
            let last = last.unwrap();
            let difference = whole.sum().abs_diff(last.sum()) as f64 / whole.sum() as f64;
            assert!(difference < 0.02, "room for {room}: {difference}");
        }
    }

    /// A floor far into the distance with a detailed image, bumps and shine, and a cut-out sign.
    fn detailed_scene(images: usize, size: u32) -> Scene {
        use crate::{model::Image, scene};
        let mut scene = crate::scenes::by_name("demo").unwrap();
        let picture = |seed: u32| {
            image::RgbaImage::from_fn(size, size, |x, y| {
                let (u, v) = (x * 1024 / size, y * 1024 / size);
                let lines = u32::from(u % 64 < 4 || v % 64 < 4) * 120;
                let spot = ((u / 64 * 37 + v / 64 * 91 + seed * 53) % 200) as u8;
                let fine = ((x ^ y) % 16) as u8 * 2;
                let alpha = if (u / 32 + v / 32) % 4 == 0 { 0 } else { 255 };
                image::Rgba([spot, (lines + 60) as u8, 90 + fine, alpha])
            })
        };
        scene.images = (0..images as u32)
            .map(|seed| Arc::new(Image::of(picture(seed))))
            .collect();
        for (index, material) in scene.materials.iter_mut().enumerate() {
            let image = |offset| Some((index * 3 + offset) % images);
            material.images = scene::Images {
                color: image(0),
                normal: image(1),
                surface: image(2),
                ..scene::Images::NONE
            };
            if index % 2 == 1 {
                material.images.cutoff = 0.5;
            }
        }
        for mesh in &mut scene.meshes {
            let mut new = (**mesh).clone();
            new.tiled = true;
            *mesh = Arc::new(new);
        }
        scene
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn lamps_stay_right_when_another_picture_switches_virtual_texturing() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let canvas = Canvas::new(&gpu, SIZE);
        let scene = crate::scenes::by_name("night").unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let plain = "none+lights+clusters";
        let tiles = "none+lights+clusters+virtualtexturing";
        let picture = |renderer: &mut Renderer, settings: &str, time: f32| {
            let frame = Frame {
                camera: (renderer.scene.path)(time),
                settings: Settings::parse(settings).unwrap(),
                ..frame(renderer, 0.0)
            };
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        };
        let expected = picture(&mut renderer, plain, 5.0);
        picture(&mut renderer, plain, 0.0);
        let mut side = renderer.side(SIZE, Settings::parse(tiles).unwrap());
        renderer.swap(&mut side);
        picture(&mut renderer, tiles, 0.0);
        renderer.swap(&mut side);
        assert!(picture(&mut renderer, tiles, 5.0).difference(&expected) < 0.1);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn glass_can_be_traced_after_another_picture_used_tiles() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let glass = Graph {
            blend: Blend::Translucent,
            ..Graph::default()
        };
        let scene = Library::new().scene(&with_graph(glass), Moves::Game);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let canvas = Canvas::new(&gpu, SIZE);
        let [plain, tiles] = ["none+sun", "none+sun+virtualtexturing"];
        let frames = [plain, tiles].map(|settings| Frame {
            settings: Settings::parse(settings).unwrap(),
            ..frame(&renderer, 0.0)
        });
        let find_surfaces = |renderer: &mut Renderer| {
            renderer.fit(frames[0].settings);
            renderer.prepare(&frames[0]);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            renderer.draw_surfaces(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
        };
        find_surfaces(&mut renderer);
        let mut side = renderer.side(SIZE, frames[1].settings);
        renderer.swap(&mut side);
        renderer.draw(&canvas.view, &frames[1], None);
        renderer.swap(&mut side);
        find_surfaces(&mut renderer);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn glass_is_seen_through_water() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let canvas = Canvas::new(&gpu, SIZE);
        // With an opacity of 1, it should look like something solid, in the same fog.
        let draw = |height: f32, settings: &str, blend: Blend, hidden: bool| {
            let mut graph = Graph {
                blend,
                ..Graph::default()
            };
            graph.set(1, "opacity", Value::Number(1.0)).unwrap();
            let mut document = with_graph(graph);
            document.world.fog = 0.05;
            document.objects[1].position.y = height;
            document.objects[1].hidden = hidden;
            let mut water = Object::new(Shape::Water);
            water.scale = Vec3::new(30.0, 1.0, 30.0);
            water.position = Vec3::Y * 1.5;
            document.objects.push(water);
            let scene = Library::new().scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut frame = Frame {
                settings: Settings::parse(settings).unwrap(),
                ..frame(&renderer, 0.0)
            };
            frame.camera = Camera::new(Vec3::new(0.0, 5.0, 4.0), Vec3::Y);
            for _ in 0..3 {
                renderer.draw(&canvas.view, &frame, None);
            }
            canvas.read(&gpu).unwrap()
        };
        for settings in ["none+sun+sky", "none+sun+sky+volumetrics"] {
            for height in [0.6, 2.5] {
                let solid = draw(height, settings, Blend::Opaque, false);
                let there = solid.difference(&draw(height, settings, Blend::Opaque, true));
                let other = solid.difference(&draw(height, settings, Blend::Translucent, false));
                println!("{settings}, {height}: {there} to nothing, {other} to solid");
                assert!(there > 0.3 && other < there * 0.1, "{settings}, {height}");
            }
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn rough_glass_shows_what_is_far_away() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let canvas = Canvas::new(&gpu, SIZE);
        // The wall grows with the distance, so it always looks the same.
        let [near, far] = [20.0, 600.0].map(|distance| {
            let mut graph = Graph {
                blend: Blend::Translucent,
                ..Graph::default()
            };
            graph.set(1, "roughness", Value::Number(0.4)).unwrap();
            graph.set(1, "opacity", Value::Number(0.0)).unwrap();
            graph.set(1, "refraction", Value::Number(1.5)).unwrap();
            let mut document = with_graph(graph);
            document.world.fog = 0.0;
            document.objects[1].shape = Shape::Cube;
            document.objects[1].scale = Vec3::new(1.0, 1.0, 0.1);
            document.objects[1].position = Vec3::Y * 50.0;
            let mut wall = Object::new(Shape::Cube);
            wall.color = [0.8, 0.02, 0.02];
            wall.scale = Vec3::new(distance * 4.0, distance * 4.0, 1.0);
            wall.position = Vec3::new(0.0, 50.0, -distance);
            document.objects.push(wall);
            let scene = Library::new().scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut frame = Frame {
                settings: Settings::parse("none+sky").unwrap(),
                ..frame(&renderer, 0.0)
            };
            frame.camera = Camera::new(Vec3::new(0.0, 50.0, 2.0), Vec3::Y * 50.0);
            renderer.draw(&canvas.view, &frame, None);
            let picture = canvas.read(&gpu).unwrap();
            save_for_a_look(&picture, &format!("rough-{distance}"));
            picture
        });
        let difference = near.difference(&far);
        println!("{difference}");
        assert!(difference < 3.0);
    }

    /// Such a material needs another picture for its light, next to the one for what pixels ask for.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn materials_with_nodes_that_glow_work_with_virtual_texturing() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let scene = Library::new().scene(&with_graph(everything(1)), Moves::Game);
        assert!(scene.graphs.glow);
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let canvas = Canvas::new(&gpu, SIZE);
        let [whole, tiled] = [false, true].map(|on| {
            let mut frame = frame(&renderer, 0.0);
            frame.settings.switch("virtualtexturing", on);
            frame.settings.switch("upscaling", false);
            frame.settings.switch("gi", false);
            (renderer.number, renderer.previous) = (0, None);
            renderer.draw(&canvas.view, &frame, None);
            canvas.read(&gpu).unwrap()
        });
        assert!(tiled.difference(&whole) < 0.1);
    }

    /// What DLSS gets, here with the upscaler of Maximus.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn upscaling_keeps_more_of_finer_images() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = UVec2::new(640, 360);
        let camera = Camera::new(Vec3::new(1.1, 0.5, 1.3), Vec3::new(0.0, 0.3, 0.0));
        let draw = |size: UVec2, settings: &str, pixel: f32, frames: u32| {
            let scene = detailed_scene(9, 1024);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            renderer.image_pixel = Some(pixel);
            let canvas = Canvas::new(&gpu, size);
            for _ in 0..frames {
                let frame = Frame {
                    camera,
                    settings: Settings::parse(settings).unwrap(),
                    ..frame(&renderer, 0.0)
                };
                renderer.draw(&canvas.view, &frame, None);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            }
            canvas.read(&gpu).unwrap()
        };
        let plain = "none+sun+sky";
        let fine = draw(size * 4, plain, 1.0, 1).smaller(4);
        for way in ["", "+virtualtexturing"] {
            let small = format!("{plain}+upscaling+scale50{way}");
            let [usual, finer] =
                [1.0, 0.25].map(|pixel| draw(size, &small, pixel, 40).difference(&fine));
            println!("{small}: {usual} with the usual images, {finer} with finer ones");
            assert!(finer < usual);
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn virtual_texturing_draws_the_same_with_fewer_pixels() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let size = UVec2::new(640, 360);
        let canvas = Canvas::new(&gpu, size);
        // An NVIDIA card rounds a little differently inside a tile, which turns a few dozen pixels at
        // the edges of holes into holes, or the other way around. That alone makes about 1.5.
        const MOST: f32 = 2.0;
        // Close to the cube, over a floor that goes far away.
        let camera = Camera::new(Vec3::new(1.1, 0.5, 1.3), Vec3::new(0.0, 0.3, 0.0));
        let new = || Renderer::new(&gpu, detailed_scene(9, 1024), picture::FORMAT, size);
        let picture = |renderer: &mut Renderer, settings: &str| {
            let frame = Frame {
                camera,
                settings: Settings::parse(settings).unwrap(),
                ..frame(renderer, 0.0)
            };
            renderer.draw_settled(&canvas.view, &frame);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            canvas.read(&gpu).unwrap()
        };
        let mut renderer = new();
        for plain in [
            "none+sun+sky+shadows",
            "none+sun+sky+shadows+virtualizedgeometry",
            "none+sun+sky+shadows+virtualshadows",
            "none+sun+sky+culling+occlusion",
        ] {
            let tiles = format!("{plain}+virtualtexturing");
            let mut first = |settings: &str| {
                renderer.previous = None;
                picture(&mut renderer, settings)
            };
            let whole = first(plain);
            let tiled = first(&tiles);
            let again = first(plain);
            assert!(whole == again, "it left something behind");
            let difference = tiled.difference(&whole);
            println!("{tiles}: {difference}");
            if let Some(dir) = std::env::var_os("MAXIMUS_TEST_PICTURES") {
                let dir = std::path::PathBuf::from(dir);
                whole.save(&dir.join(format!("{plain}.png"))).unwrap();
                tiled.save(&dir.join(format!("{tiles}.png"))).unwrap();
            }
            assert!(difference < MOST, "{difference}");
        }
        // Without waiting it starts blurry, and gets there.
        let whole = picture(&mut renderer, "none+sun+sky");
        let mut renderer = new();
        renderer.loads_in_background = true;
        let tiles = "none+sun+sky+virtualtexturing";
        let blurry = picture(&mut renderer, tiles).difference(&whole);
        for _ in 0..40 {
            picture(&mut renderer, tiles);
        }
        let sharp = picture(&mut renderer, tiles).difference(&whole);
        let (loaded, all) = (renderer.shared.data.virtual_textures.as_ref())
            .unwrap()
            .counts();
        println!("{blurry} at first, then {sharp}, with {loaded} of {all} tiles");
        assert!(sharp < MOST && sharp * 2.0 < blurry);
        assert!(loaded > 0 && loaded < all);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_cloak_swings_in_realtime_and_path_traced() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let canvas = Canvas::new(&gpu, SIZE);
        let mut library = Library::new();
        let file = crate::model::tests::write_pillar_of("swings", "Cloak");
        let mut pillar = library.import(&file).unwrap().0.remove(0);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        pillar.position = Vec3::ZERO;
        // It stands still, but its object doesn't.
        (pillar.circle, pillar.circling) = ([1.0; 2], 200.0);
        let mut document = Document::default();
        document.objects.remove(1);
        document.objects.push(pillar);
        let mut pictures = [true, false].map(|is_loose| {
            if !is_loose {
                let pillar = document.objects.last_mut().unwrap();
                pillar.animator.as_mut().unwrap().loose.clear();
            }
            let scene = library.scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut frame = frame(&renderer, 0.7);
            frame.settings.switch("gi", false);
            renderer.draw_settled(&canvas.view, &frame);
            let realtime = canvas.read(&gpu).unwrap();
            let traced = Live::is_possible(&gpu).then(|| {
                let mut live = Live::new(&gpu, &renderer).unwrap();
                trace(&gpu, &mut renderer, &mut live, 0.7)
            });
            (realtime, traced)
        });
        let (stiff, loose) = pictures.split_last_mut().unwrap();
        for (name, loose, stiff) in [
            ("realtime", Some(&loose[0].0), Some(&stiff.0)),
            ("path traced", loose[0].1.as_ref(), stiff.1.as_ref()),
        ] {
            let (Some(loose), Some(stiff)) = (loose, stiff) else {
                continue;
            };
            save_for_a_look(loose, &format!("swings-{name}"));
            save_for_a_look(stiff, &format!("stiff-{name}"));
            let difference = loose.difference(stiff);
            println!("{name}: {difference} apart");
            assert!(difference > 0.5, "{name}: {difference}");
        }
    }
}
