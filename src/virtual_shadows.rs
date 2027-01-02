//! The sun's shadow with virtual shadow maps: sharp at any distance.
//!
//! The shadow has ten levels, each with texels twice as large as the one before. Together they would
//! have hundreds of millions of texels, so they are cut into pages, and only those that a pixel
//! needs are drawn. A page stays until something in it moves or its place is needed. Each frame
//! tells which pages it would have liked, and the next ones draw them. Until then a coarser page has
//! to do. After "Virtual Shadow Maps" in Unreal Engine 5.

use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Mat4, UVec2, Vec2, Vec3, Vec4};
use wgpu::{BufferUsages, TextureFormat as Format, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    materials::Graphs,
    profiler::Profiler,
    scene::Scene,
    scene_data::{MeshRange, SceneData},
    shadows,
    visibility::Visibility,
};

/// Must match common.wgsl, like the next three.
const LEVELS: usize = 10;
const WINDOW: i32 = 64;
const PAGE: u32 = 128;
const ATLAS_PAGES: UVec2 = UVec2::new(64, 32);
/// The width of a page of the first level, in meters. Must match `page_size` in common.wgsl.
const FIRST_SIZE: f32 = 0.25;
/// How far things can be from each other along the sun's light. Precise to a fraction of a
/// millimeter.
const DEPTH: f32 = 8192.0;
const ENTRIES: usize = LEVELS * (WINDOW * WINDOW) as usize;
/// The most pages that are drawn at once.
const TOGETHER: usize = 256;
/// The texels of a page, and of its border. Must match common.wgsl.
const PAGE_INSIDE: f32 = 120.0;
const PAGE_BORDER: f32 = 4.0;
/// The most pages in a frame, if the others can wait.
const EACH_FRAME: usize = 64;
/// How many objects can be drawn into how many pages at once, in total.
const MOST_PAIRS: u64 = 1 << 20;
/// Pages of these levels are always there, this many in each direction. They are what is seen until
/// better ones are drawn.
const ALWAYS: [usize; 2] = [6, 8];
const ALWAYS_AROUND: i32 = 2;
/// In the levels from here on, the wind moves plants by less than about a texel.
const SWAYING: usize = 6;
/// Further than this from the camera, in meters, shadows don't follow plants that only sway. In a
/// forest, all pages would have to be drawn again in every frame.
const SWAYS_WITHIN: f32 = 20.0;
/// The most pages in a frame that are drawn again only because plants sway.
const SWAYING_EACH_FRAME: usize = 8;
/// How many more times a single picture is drawn at most, until all its pages are there.
pub const SETTLES_AFTER: u32 = 4;

/// Must match `SunPages` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SunPages {
    to_map: [Vec4; 3],
    windows: [[i32; 4]; LEVELS],
    coarser: f32,
    page_count: u32,
    padding: [u32; 2],
}

/// Must match `PageToDraw` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PageToDraw {
    place: [i32; 2],
    level: u32,
    slot: u32,
}

/// Which page of which level.
type Name = (usize, IVec2);

#[derive(Clone, Copy)]
struct Page {
    name: Name,
    /// The last frame that needed it.
    used: u64,
    /// The frame that drew it last. 0 if none did.
    drawn: u64,
    /// Something in it is somewhere else now.
    is_old: bool,
    /// Only the holes in it have finer edges now, so what moves comes first.
    can_wait: bool,
    /// Nothing but the wind made it old.
    only_sways: bool,
}

/// What `outdate_moving` has to look at, to not go through all objects in every frame.
#[derive(Default)]
struct Moving {
    /// The place and number of each object that sways but does not move otherwise.
    plants: Vec<(Vec3, u32)>,
    others: Vec<u32>,
}

impl Moving {
    fn new(scene: &Scene) -> Self {
        let mut all = Self::default();
        for (number, object) in scene.objects.iter().enumerate() {
            if object.motion.is_some() {
                all.others.push(number as u32);
            } else if object.sway > 0.0 {
                let place = object.transform_at(0.0).w_axis.truncate();
                all.plants.push((place, number as u32));
            }
        }
        all
    }
}

/// How the sun looks at the world.
#[derive(Clone, Copy, PartialEq)]
struct Sun {
    direction: Vec3,
    /// A place close to the camera. Far from here, numbers get less precise.
    origin: Vec3,
}

impl Sun {
    /// To meters to the right and up, and to how far from the sun something is, from 0 to 1.
    fn to_map(self) -> Mat4 {
        let up = if self.direction.y.abs() > 0.99 {
            Vec3::X
        } else {
            Vec3::Y
        };
        let right = up.cross(self.direction).normalize();
        let up = self.direction.cross(right);
        let rows = Mat4::from_cols(
            right.extend(-right.dot(self.origin)),
            up.extend(-up.dot(self.origin)),
            (-self.direction / DEPTH).extend(0.5 + self.direction.dot(self.origin) / DEPTH),
            Vec4::W,
        );
        rows.transpose()
    }
}

/// The pages that a frame needed, on their way back from the graphics card.
struct Answer {
    buffer: wgpu::Buffer,
    /// The first page of each level then.
    windows: [IVec2; LEVELS],
    /// How much coarser the levels were.
    coarser: f32,
    frame: u64,
    state: Arc<AtomicBool>,
    is_waiting: bool,
}

struct Pipelines {
    count: wgpu::ComputePipeline,
    make_room: wgpu::ComputePipeline,
    write: wgpu::ComputePipeline,
    empty: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    cutout: wgpu::RenderPipeline,
    /// Whether `cutout` reads images in tiles.
    tiles: bool,
    light: wgpu::ComputePipeline,
}

/// What depends on what is in the scene.
struct Bindings {
    draws: wgpu::Buffer,
    cull: [wgpu::BindGroup; 3],
    empty: wgpu::BindGroup,
    solid: wgpu::BindGroup,
    cutout: wgpu::BindGroup,
}

/// What it reads.
pub struct Inputs<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub scene: &'a Scene,
    pub data: &'a SceneData,
    pub visibility: &'a Visibility,
    pub frame_buffer: &'a wgpu::Buffer,
}

/// What a frame shows.
pub struct Now {
    pub camera: Vec3,
    pub sun: Vec3,
    pub time: f32,
    /// Whether the wind moves plants.
    pub is_windy: bool,
}

pub struct VirtualShadows {
    pipelines: Pipelines,
    atlas: TextureView,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    pages_buffer: wgpu::Buffer,
    table_buffer: wgpu::Buffer,
    wanted_buffer: wgpu::Buffer,
    pairs: wgpu::Buffer,
    bindings: Bindings,
    pages: Vec<Option<Page>>,
    /// For each `entry`, which of `pages` it is, counted from 1. 0 is none.
    places: Vec<u32>,
    /// The pages that the last known frame needed.
    wanted: Vec<Name>,
    answers: Vec<Answer>,
    sun: Option<Sun>,
    coarser: f32,
    frame: u64,
    /// What the pages show is where it was then.
    time: f32,
    /// Whether every page that was needed is drawn.
    is_complete: bool,
    /// How the wind blew when pages were drawn last.
    wind: Vec2,
    /// For each mesh, what `MeshRange::pose` was when its shadow was last drawn.
    poses: Vec<u64>,
    windows: [IVec2; LEVELS],
    moving: Moving,
}

/// How much coarser the levels have to be so that the pages fit, or how much finer they can be
/// again, after a frame that was this much coarser needed this many.
fn fitting(coarser: f32, needed: usize) -> f32 {
    let room = ATLAS_PAGES.element_product() as usize;
    if needed * 10 > room * 8 {
        (coarser + 0.5).min(LEVELS as f32)
    } else if needed * 3 < room {
        (coarser - 0.5).max(0.0)
    } else {
        coarser
    }
}

fn page_size(level: usize) -> f32 {
    FIRST_SIZE * (1 << level) as f32
}

fn entry((level, page): Name) -> usize {
    let wrapped = page & (WINDOW - 1);
    ((level as i32 * WINDOW + wrapped.y) * WINDOW + wrapped.x) as usize
}

fn is_inside(windows: &[IVec2; LEVELS], (level, page): Name) -> bool {
    let place = page - windows[level];
    place.min_element() >= 0 && place.max_element() < WINDOW
}

/// The page with this place in the table, if the first page of each level is one of `windows`.
fn name_of(windows: &[IVec2; LEVELS], entry: usize) -> Name {
    let window = WINDOW as usize;
    let level = entry / (window * window);
    let wrapped = IVec2::new((entry % window) as i32, (entry / window % window) as i32);
    let first = windows[level];
    (level, first + ((wrapped - first) & (WINDOW - 1)))
}

impl Pipelines {
    fn new(device: &wgpu::Device, graphs: &Graphs, tiles: bool) -> Self {
        let source = include_str!("shaders/virtual_cull.wgsl");
        let cull = gfx::shader(device, "virtual shadow culling", source);
        let source = include_str!("shaders/virtual_light.wgsl");
        let light = gfx::shader(device, "virtual shadows", source);
        let [solid, cutout] =
            [false, true].map(|cutout| draw_pipeline(device, graphs, tiles, cutout));
        Self {
            count: gfx::compute_pipeline(device, "count pairs", &cull, "count_pairs"),
            make_room: gfx::compute_pipeline(device, "make room", &cull, "make_room"),
            write: gfx::compute_pipeline(device, "write pairs", &cull, "write_pairs"),
            empty: empty_pipeline(device, &module(device, graphs, false)),
            solid,
            cutout,
            tiles,
            light: gfx::compute_pipeline(device, "virtual shadows", &light, "main"),
        }
    }
}

const LABEL: &str = "virtual shadow";

fn module(device: &wgpu::Device, graphs: &Graphs, tiles: bool) -> wgpu::ShaderModule {
    let source = source();
    gfx::material_shader(device, LABEL, graphs, &source, tiles)
}

fn source() -> String {
    [
        include_str!("shaders/shadow.wgsl"),
        include_str!("shaders/virtual_shadow.wgsl"),
    ]
    .concat()
}

fn draw_pipeline(
    device: &wgpu::Device,
    graphs: &Graphs,
    tiles: bool,
    cutout: bool,
) -> wgpu::RenderPipeline {
    let module = module(device, graphs, tiles);
    match cutout {
        true => shadows::mesh_pipeline(device, LABEL, &module, "vs_page_cutout", Some("fs_cutout")),
        false => shadows::mesh_pipeline(device, LABEL, &module, "vs_page", None),
    }
}

/// Fills pages with nothing, before anything is drawn into them.
fn empty_pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(LABEL),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_empty"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: shadows::FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    })
}

/// Whether a graph decides where some material has holes.
fn has_graph_holes(scene: &Scene) -> bool {
    (scene.materials.iter()).any(|material| material.is_cut_out() && material.graph != 0)
}

/// Whether shadows look the same after an edit of the materials. Only holes can be seen in them, not
/// colors, which change all the time while someone picks one.
fn have_same_holes(old: &Scene, new: &Scene) -> bool {
    let pairs = old.materials.iter().zip(&new.materials);
    old.materials.len() == new.materials.len()
        && pairs
            .into_iter()
            .all(|(old, new)| old == new || !old.is_cut_out() && !new.is_cut_out())
        && (old.graphs.parameters == new.graphs.parameters || !has_graph_holes(new))
}

/// The most that the wind can move anything this high above the foot of an object. `wind` is its
/// speed, times how much the object sways. Must match `sway_reach` and `bend` in common.wgsl.
fn sway_reach(height: f32, wind: f32) -> f32 {
    let square = height * height;
    let bend = 0.01 * square / (1.0 + 0.12 * height) + 0.3 * square / (1.0 + 3.0 * square);
    (bend * 1.5 + 0.05) * wind * 0.1
}

impl VirtualShadows {
    /// All pages are in one texture, so what is drawn has to be cut off where its page ends.
    pub fn is_possible(device: &wgpu::Device) -> bool {
        device.features().contains(wgpu::Features::CLIP_DISTANCES)
    }

    pub fn new(inputs: &Inputs) -> Self {
        let device = inputs.device;
        let pipelines = Pipelines::new(device, &inputs.scene.graphs, inputs.data.has_tiles());
        let size = ATLAS_PAGES * PAGE;
        let usage = Usage::RENDER_ATTACHMENT;
        let atlas = gfx::texture(
            device,
            "virtual shadows",
            size.into(),
            shadows::FORMAT,
            usage,
        );
        let buffer = |label, size, usage| gfx::empty_buffer(device, label, size, usage);
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let bits = (ENTRIES / 8) as u64;
        let params = buffer(
            "sun pages",
            size_of::<SunPages>() as u64,
            BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        );
        let page = size_of::<PageToDraw>() as u64;
        let pages_buffer = buffer("pages to draw", TOGETHER as u64 * page, storage);
        let table_buffer = buffer("page table", ENTRIES as u64 * 4, storage);
        let wanted_buffer = buffer("wanted pages", bits, storage | BufferUsages::COPY_SRC);
        let pairs = buffer("objects in pages", MOST_PAIRS * 8, storage);
        let answers = (0..3).map(|_| Answer {
            buffer: buffer(
                "known pages",
                bits,
                BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            ),
            windows: [IVec2::ZERO; LEVELS],
            coarser: 0.0,
            frame: 0,
            state: Arc::default(),
            is_waiting: false,
        });
        let answers = answers.collect();
        let shared = [&params, &pages_buffer, &pairs];
        Self {
            bindings: bind(&pipelines, shared, inputs),
            pipelines,
            atlas,
            sampler: gfx::shadow_sampler(device, "virtual shadows"),
            params,
            pages_buffer,
            table_buffer,
            wanted_buffer,
            pairs,
            pages: vec![None; ATLAS_PAGES.element_product() as usize],
            places: vec![0; ENTRIES],
            wanted: Vec::new(),
            answers,
            sun: None,
            coarser: 0.0,
            frame: 0,
            time: 0.0,
            is_complete: false,
            wind: Vec2::ZERO,
            poses: Vec::new(),
            windows: [IVec2::ZERO; LEVELS],
            moving: Moving::new(inputs.scene),
        }
    }

    /// Call after every edit. `replaced` if there are new buffers.
    pub fn scene_changed(
        &mut self,
        inputs: &Inputs,
        old: &Scene,
        replaced: bool,
        new_graphs: bool,
    ) {
        self.moving = Moving::new(inputs.scene);
        if replaced || new_graphs {
            self.bind_again(inputs, new_graphs);
        }
        let (new, time) = (inputs.scene, self.time);
        let same_count = old.objects.len() == new.objects.len();
        if replaced || new_graphs || !same_count || !have_same_holes(old, new) {
            self.outdate_all();
            return;
        }
        for (old, new) in old.objects.iter().zip(&new.objects) {
            let places = [old, new].map(|object| object.transform_at(time));
            if places[0] != places[1] || old.material != new.material || old.sway != new.sway {
                let speed = self.wind.length();
                let reach = [old, new].map(|object| object.sway * speed);
                let mesh = &inputs.data.meshes[new.mesh];
                self.outdate_around(mesh, &places, reach[0].max(reach[1]), LEVELS, false);
            }
        }
    }

    /// Call when there are other images, or tiles of them.
    pub fn images_replaced(&mut self, inputs: &Inputs) {
        self.bind_again(inputs, false);
        self.outdate_all();
    }

    fn bind_again(&mut self, inputs: &Inputs, new_graphs: bool) {
        let tiles = inputs.data.has_tiles();
        if new_graphs || self.pipelines.tiles != tiles {
            let graphs = &inputs.scene.graphs;
            self.pipelines.cutout = draw_pipeline(inputs.device, graphs, tiles, true);
            self.pipelines.tiles = tiles;
        }
        let shared = [&self.params, &self.pages_buffer, &self.pairs];
        self.bindings = bind(&self.pipelines, shared, inputs);
    }

    /// Draws again what shows a mesh at one of these places. `wind` is its speed, times how much the
    /// object sways.
    fn outdate_around(
        &mut self,
        mesh: &MeshRange,
        places: &[Mat4],
        wind: f32,
        levels: usize,
        only_sways: bool,
    ) {
        let Some(to_map) = self.sun.map(Sun::to_map) else {
            return;
        };
        for place in places {
            let axes = [place.x_axis, place.y_axis, place.z_axis].map(|axis| axis.length());
            let radius = mesh.radius * axes.into_iter().fold(0.0, f32::max);
            let center = place.transform_point3(mesh.center);
            let top = center.y + radius - place.w_axis.y;
            let radius = radius + sway_reach(top.max(0.0), wind);
            let center = to_map.transform_point3(center);
            for (level, first) in self.windows.iter().enumerate().take(levels) {
                let size = page_size(level);
                let around = Vec2::splat(radius + size * 0.05);
                let [low, high] = [center.truncate() - around, center.truncate() + around]
                    .map(|corner| (corner / size).floor().as_ivec2());
                let (low, high) = (low.max(*first), high.min(*first + WINDOW - 1));
                for y in low.y..=high.y {
                    for x in low.x..=high.x {
                        if let Some(slot) = self.slot((level, IVec2::new(x, y)))
                            && let Some(page) = &mut self.pages[slot]
                        {
                            page.only_sways = only_sways && (page.only_sways || !page.is_old);
                            (page.is_old, page.can_wait) = (true, false);
                        }
                    }
                }
            }
        }
    }

    /// Draws every page again when there is time.
    pub fn outdate_all(&mut self) {
        for page in self.pages.iter_mut().flatten() {
            (page.is_old, page.can_wait, page.only_sways) = (true, false, false);
        }
    }

    /// Draws every page again once nothing else is old. For finer images.
    pub fn refine_all(&mut self) {
        for page in self.pages.iter_mut().flatten().filter(|page| !page.is_old) {
            (page.is_old, page.can_wait) = (true, true);
        }
    }

    /// False if the last picture had to do without some pages. The next one can have them.
    pub fn is_complete(&self) -> bool {
        self.is_complete
    }

    /// Reads which pages were needed. With `wait`, those of the last frame.
    fn read_answers(&mut self, device: &wgpu::Device, wait: bool) {
        if wait {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        }
        // The newest is the last.
        self.answers.sort_by_key(|answer| answer.frame);
        for answer in &mut self.answers {
            if !answer.is_waiting || !answer.state.load(Ordering::Acquire) {
                continue;
            }
            answer.is_waiting = false;
            answer.state.store(false, Ordering::Release);
            if let Ok(bytes) = answer.buffer.slice(..).get_mapped_range() {
                let words: Vec<u32> = bytemuck::pod_collect_to_vec(&bytes);
                self.wanted.clear();
                for (index, mut word) in words.into_iter().enumerate() {
                    while word != 0 {
                        let entry = index * 32 + word.trailing_zeros() as usize;
                        self.wanted.push(name_of(&answer.windows, entry));
                        word &= word - 1;
                    }
                }
                self.coarser = fitting(answer.coarser, self.wanted.len());
            }
            answer.buffer.unmap();
        }
    }

    /// Draws again what moves.
    fn outdate_moving(
        &mut self,
        scene: &Scene,
        data: &SceneData,
        camera: Vec3,
        now: f32,
        is_windy: bool,
    ) {
        let before = std::mem::replace(&mut self.time, now);
        let wind = match is_windy {
            true => (scene.sky)(now).weather.wind(),
            false => Vec2::ZERO,
        };
        // Characters can bend while nothing else moves.
        let mut bent = vec![false; data.meshes.len()];
        self.poses.resize(data.meshes.len(), 0);
        for (mesh, known) in self.poses.iter_mut().enumerate() {
            let pose = data.meshes[mesh].pose;
            bent[mesh] = std::mem::replace(known, pose) != pose;
        }
        for object in scene.objects.iter().filter(|object| bent[object.mesh]) {
            let place = [object.transform_at(now)];
            self.outdate_around(&data.meshes[object.mesh], &place, 0.0, LEVELS, false);
        }
        let old_wind = std::mem::replace(&mut self.wind, wind);
        let wind_changed = old_wind != wind;
        if before == now && !wind_changed {
            return;
        }
        // Holes can move with the time.
        if scene.graphs.change && has_graph_holes(scene) {
            self.outdate_all();
            return;
        }
        let speed = wind.length().max(old_wind.length());
        // Far away, it can't be seen that plants sway, but all of them have to stand still or bend.
        let levels = if wind_changed { LEVELS } else { SWAYING };
        let moving = std::mem::take(&mut self.moving);
        for (place, number) in moving.plants.iter().filter(|_| speed > 0.0) {
            if !wind_changed && place.distance_squared(camera) > SWAYS_WITHIN * SWAYS_WITHIN {
                continue;
            }
            let object = &scene.objects[*number as usize];
            let (mesh, place) = (&data.meshes[object.mesh], [object.transform_at(now)]);
            self.outdate_around(mesh, &place, speed * object.sway, levels, !wind_changed);
        }
        for number in &moving.others {
            let object = &scene.objects[*number as usize];
            let (mesh, speed) = (&data.meshes[object.mesh], speed * object.sway);
            let places = [before, now].map(|time| object.transform_at(time));
            if places[0] != places[1] {
                self.outdate_around(mesh, &places, speed, LEVELS, false);
            } else if speed > 0.0 {
                self.outdate_around(mesh, &places, speed, levels, false);
            }
        }
        self.moving = moving;
    }

    /// Which of `pages` shows this, if any. Only for pages inside the windows.
    fn slot(&self, name: Name) -> Option<usize> {
        let slot = self.places[entry(name)].checked_sub(1)? as usize;
        self.pages[slot]
            .is_some_and(|page| page.name == name)
            .then_some(slot)
    }

    /// Finds a place for a page that isn't there yet.
    fn add(&mut self, name: Name, free: &mut Vec<usize>) -> Option<usize> {
        let slot = free.pop()?;
        if let Some(gone) = self.pages[slot].take() {
            self.places[entry(gone.name)] = 0;
        }
        self.pages[slot] = Some(Page {
            name,
            used: self.frame,
            drawn: 0,
            is_old: true,
            can_wait: false,
            only_sways: false,
        });
        self.places[entry(name)] = slot as u32 + 1;
        Some(slot)
    }

    /// Draws the pages that are missing, or some of them, before anything is lit. With `all`, none
    /// has to wait for the next frame.
    pub fn draw_pages(
        &mut self,
        inputs: &Inputs,
        Now {
            camera,
            sun,
            time,
            is_windy,
        }: Now,
        all: bool,
        profiler: &mut Option<&mut Profiler>,
    ) {
        self.frame += 1;
        self.read_answers(inputs.device, all);
        let known = self
            .sun
            .filter(|known| known.direction == sun && known.origin.distance(camera) < 2000.0);
        let turned = known.is_none();
        if turned {
            // Nothing that was drawn is of use from another side.
            self.pages.fill(None);
            self.places.fill(0);
        }
        let sun = known.unwrap_or(Sun {
            direction: sun,
            // The same for cameras close to each other, so that they see the same texels.
            origin: (camera / 256.0).round() * 256.0,
        });
        if self.sun.is_some_and(|known| known.origin != sun.origin) {
            self.wanted = self.moved(sun);
        }
        self.sun = Some(sun);
        let to_map = sun.to_map();
        let center = to_map.transform_point3(camera).truncate();
        self.windows = std::array::from_fn(|level| {
            (center / page_size(level)).floor().as_ivec2() - WINDOW / 2
        });
        // Nobody tells the others when something in them moves.
        for page in &mut self.pages {
            if let Some(gone) = page.take_if(|page| !is_inside(&self.windows, page.name)) {
                self.places[entry(gone.name)] = 0;
            }
        }
        self.outdate_moving(inputs.scene, inputs.data, camera, time, is_windy);

        let mut needed: Vec<Name> = Vec::new();
        for level in ALWAYS {
            let middle = self.windows[level] + WINDOW / 2;
            for y in -ALWAYS_AROUND..=ALWAYS_AROUND {
                for x in -ALWAYS_AROUND..=ALWAYS_AROUND {
                    needed.push((level, middle + IVec2::new(x, y)));
                }
            }
        }
        let own: HashSet<_> = needed.iter().copied().collect();
        needed.extend(self.wanted.iter().filter(|name| !own.contains(name)));
        needed.retain(|name| is_inside(&self.windows, *name));
        // Coarse ones first, because they can stand in for the others.
        needed.sort_by_key(|(level, page)| (std::cmp::Reverse(*level), page.y, page.x));
        for name in &needed {
            if let Some(slot) = self.slot(*name)
                && let Some(page) = &mut self.pages[slot]
            {
                page.used = self.frame;
            }
        }
        let mut free: Vec<_> = (0..self.pages.len())
            .filter(|slot| self.pages[*slot].is_none_or(|page| page.used != self.frame))
            .collect();
        // The ones that weren't needed for the longest time go first, and those are taken from the
        // end.
        free.sort_by_key(|slot| std::cmp::Reverse(self.pages[*slot].map_or(0, |page| page.used)));
        let mut old = Vec::new();
        self.is_complete = true;
        for name in needed {
            let slot = self.slot(name).or_else(|| self.add(name, &mut free));
            match slot.and_then(|slot| self.pages[slot].map(|page| (slot, page))) {
                Some((slot, page)) if page.is_old => old.push((slot, page)),
                Some(_) => {}
                None => self.is_complete = false,
            }
        }
        // Those that show nothing yet before those that show how it was. While something changes in
        // each frame, all get their turn.
        old.sort_by_key(|(_, page)| (page.can_wait, page.drawn));
        // After the sun turned, the fine ones can't wait, or they would never come while it goes on.
        let limit = if all || turned {
            usize::MAX
        } else {
            EACH_FRAME
        };
        self.is_complete &= old.is_empty();
        if !all {
            let mut swaying = 0;
            old.retain(|(_, page)| {
                swaying += usize::from(page.only_sways);
                !page.only_sways || swaying <= SWAYING_EACH_FRAME
            });
        }
        old.truncate(limit);
        for part in old.chunks(TOGETHER) {
            self.draw_together(inputs, to_map, part, profiler);
        }
        self.write_params(inputs.queue, to_map, 0);
        let mut table = vec![0u32; ENTRIES];
        for (slot, page) in self.pages.iter().enumerate() {
            if let Some(page) = page
                && page.drawn > 0
                && is_inside(&self.windows, page.name)
            {
                table[entry(page.name)] = slot as u32 + 1;
            }
        }
        let table = bytemuck::cast_slice(&table);
        inputs.queue.write_buffer(&self.table_buffer, 0, table);
    }

    /// The pages that are wanted, for a sun that looks at the world from around another place.
    fn moved(&self, sun: Sun) -> Vec<Name> {
        let Some(old) = self.sun.filter(|old| old.direction == sun.direction) else {
            // From another side, they are about where they were around the camera.
            return self.wanted.clone();
        };
        let change = sun.to_map() * old.to_map().inverse();
        let moved = self.wanted.iter().map(|(level, page)| {
            let size = page_size(*level);
            let middle = (page.as_vec2() + 0.5) * size;
            let middle = change.transform_point3(middle.extend(0.5)).truncate();
            (*level, (middle / size).floor().as_ivec2())
        });
        let moved: HashSet<_> = moved.collect();
        moved.into_iter().collect()
    }

    fn write_params(&self, queue: &wgpu::Queue, to_map: Mat4, page_count: usize) {
        let params = SunPages {
            to_map: [to_map.row(0), to_map.row(1), to_map.row(2)],
            windows: self.windows.map(|first| [first.x, first.y, 0, 0]),
            coarser: self.coarser,
            page_count: page_count as u32,
            padding: [0; 2],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
    }

    fn draw_together(
        &mut self,
        inputs: &Inputs,
        to_map: Mat4,
        pages: &[(usize, Page)],
        profiler: &mut Option<&mut Profiler>,
    ) {
        let Inputs {
            device,
            queue,
            data,
            visibility,
            ..
        } = *inputs;
        let list: Vec<_> = (pages.iter())
            .map(|(slot, page)| PageToDraw {
                place: page.name.1.to_array(),
                level: page.name.0 as u32,
                slot: *slot as u32,
            })
            .collect();
        self.write_params(queue, to_map, pages.len());
        queue.write_buffer(&self.pages_buffer, 0, bytemuck::cast_slice(&list));
        let wanted = visibility.foresee(data, |center, radius, found| {
            let center = to_map.transform_point3(center).truncate();
            for (_, page) in pages {
                let size = page_size(page.name.0);
                let low = page.name.1.as_vec2() * size;
                // A little more than the border of the page.
                let around = size * 1.1 * PAGE_BORDER / PAGE_INSIDE;
                let nearest = center.clamp(low - around, low + size + around);
                if center.distance(nearest) <= radius {
                    found(size / PAGE_INSIDE);
                }
            }
        });
        let draws = bytemuck::cast_slice(visibility.empty_draws());
        queue.write_buffer(&self.bindings.draws, 0, draws);
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = gfx::compute_pass(&mut encoder, profiler, "cull pages");
        let groups = data.object_count.div_ceil(64);
        let Pipelines {
            count,
            make_room,
            write,
            ..
        } = &self.pipelines;
        let steps = [(count, groups), (make_room, 1), (write, groups)];
        for ((pipeline, groups), bindings) in steps.into_iter().zip(&self.bindings.cull) {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
        }
        drop(pass);
        let name = "shadow pages";
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(name),
            depth_stencil_attachment: gfx::draw_on_depth(&self.atlas),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render(name)),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines.empty);
        pass.set_bind_group(0, &self.bindings.empty, &[]);
        pass.draw(0..4, 0..pages.len() as u32);
        for (pipeline, bindings, cutout) in [
            (&self.pipelines.solid, &self.bindings.solid, false),
            (&self.pipelines.cutout, &self.bindings.cutout, true),
        ] {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            let draws = &self.bindings.draws;
            let wanted = Some(&wanted[..]);
            visibility.draw_with(&mut pass, data, draws, 0, wanted, |batch| {
                batch.cutout == cutout
            });
        }
        drop(pass);
        queue.submit([encoder.finish()]);
        for (slot, _) in pages {
            if let Some(page) = &mut self.pages[*slot] {
                (page.drawn, page.is_old, page.only_sways) = (self.frame, false, false);
            }
        }
    }

    /// Finds out how much of the sun reaches each pixel, and which pages it needs.
    pub fn light(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        profiler: &mut Option<&mut Profiler>,
    ) {
        encoder.clear_buffer(&self.wanted_buffer, 0, None);
        gfx::compute(
            encoder,
            profiler,
            "virtual shadows",
            &self.pipelines.light,
            &target.bindings,
            target.size.into(),
        );
        if let Some(answer) = self.answers.iter_mut().find(|answer| !answer.is_waiting) {
            let size = answer.buffer.size();
            encoder.copy_buffer_to_buffer(&self.wanted_buffer, 0, &answer.buffer, 0, size);
            answer.windows = self.windows;
            answer.frame = self.frame;
            answer.coarser = self.coarser;
            answer.is_waiting = true;
            let state = answer.state.clone();
            encoder.map_buffer_on_submit(&answer.buffer, wgpu::MapMode::Read, .., move |result| {
                state.store(result.is_ok(), Ordering::Release);
            });
        }
    }
}

fn bind(
    pipelines: &Pipelines,
    [params, pages, pairs]: [&wgpu::Buffer; 3],
    inputs: &Inputs,
) -> Bindings {
    let Inputs { device, data, .. } = *inputs;
    let draws = gfx::buffer(
        device,
        "page draws",
        inputs.visibility.empty_draws(),
        BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
    );
    let all = [
        (0, inputs.frame_buffer.as_entire_binding()),
        (1, data.objects.as_entire_binding()),
        (2, inputs.visibility.infos()),
        (3, params.as_entire_binding()),
        (4, pages.as_entire_binding()),
        (5, draws.as_entire_binding()),
        (6, pairs.as_entire_binding()),
    ];
    let cull = |pipeline: &wgpu::ComputePipeline, used: &[u32]| {
        let used: Vec<_> = (all.iter())
            .filter(|(binding, _)| used.contains(binding))
            .cloned()
            .collect();
        gfx::bind(device, &pipeline.get_bind_group_layout(0), &used)
    };
    let every: Vec<_> = (0..7).collect();
    let places = [
        (0, inputs.frame_buffer.as_entire_binding()),
        (1, data.objects.as_entire_binding()),
        (10, params.as_entire_binding()),
        (11, pages.as_entire_binding()),
        (12, pairs.as_entire_binding()),
    ];
    let mut cutout = places.to_vec();
    cutout.extend([
        (4, data.materials.as_entire_binding()),
        (5, data.uvs.as_entire_binding()),
        (9, data.parameters.as_entire_binding()),
    ]);
    cutout.extend(data.image_bindings([6, 8, 7]));
    let layout = |pipeline: &wgpu::RenderPipeline| pipeline.get_bind_group_layout(0);
    Bindings {
        cull: [
            cull(&pipelines.count, &every),
            cull(&pipelines.make_room, &[5, 6]),
            cull(&pipelines.write, &every),
        ],
        empty: gfx::bind(device, &layout(&pipelines.empty), &places[3..4]),
        solid: gfx::bind(device, &layout(&pipelines.solid), &places),
        cutout: gfx::bind(device, &layout(&pipelines.cutout), &cutout),
        draws,
    }
}

/// The part of it that belongs to one picture.
pub struct Target {
    /// How much of the sun reaches each pixel, for the lighting to read.
    pub part: TextureView,
    size: UVec2,
    bindings: wgpu::BindGroup,
}

impl Target {
    pub fn new(
        device: &wgpu::Device,
        shadows: &VirtualShadows,
        size: UVec2,
        frame_buffer: &wgpu::Buffer,
        normal: &TextureView,
        depth: &TextureView,
    ) -> Self {
        let usage = Usage::STORAGE_BINDING;
        let part = gfx::texture(device, "sun part", size.into(), Format::R32Float, usage);
        let bindings = gfx::bind(
            device,
            &shadows.pipelines.light.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(normal)),
                (2, view(depth)),
                (3, shadows.params.as_entire_binding()),
                (4, shadows.table_buffer.as_entire_binding()),
                (5, shadows.wanted_buffer.as_entire_binding()),
                (6, view(&shadows.atlas)),
                (7, wgpu::BindingResource::Sampler(&shadows.sampler)),
                (8, view(&part)),
            ],
        );
        Self {
            part,
            size,
            bindings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Images, Material};

    #[test]
    fn levels_settle_when_answers_come_late() {
        for wanted in [500.0f32, 1900.0, 2500.0, 4000.0, 9000.0] {
            // What each frame used. Its answer comes three frames later.
            let mut used = vec![0.0; 3];
            for _ in 0..60 {
                let known: f32 = used[used.len() - 3];
                used.push(fitting(known, (wanted * 0.25f32.powf(known)) as usize));
            }
            let last = &used[used.len() - 12..];
            assert!(
                last.iter().all(|coarser| *coarser == last[0]),
                "{wanted}: {last:?}"
            );
            assert!(wanted * 0.25f32.powf(last[0]) < 2048.0);
        }
    }

    #[test]
    fn every_page_around_the_camera_has_a_place_of_its_own() {
        let windows = std::array::from_fn(|level| IVec2::new(-90 + 13 * level as i32, 70));
        let mut seen = HashSet::new();
        for index in 0..ENTRIES {
            let name = name_of(&windows, index);
            assert!(is_inside(&windows, name) && seen.insert(name));
            assert_eq!(entry(name), index);
        }
    }

    #[test]
    fn the_sun_sees_what_is_closer_to_it_first() {
        for direction in [Vec3::new(0.4, 0.8, -0.3).normalize(), Vec3::Y] {
            let sun = Sun {
                direction,
                origin: Vec3::new(300.0, 20.0, -50.0),
            };
            let place = |point| sun.to_map().transform_point3(point);
            assert!(place(sun.origin).distance(Vec2::ZERO.extend(0.5)) < 1e-4);
            let [near, far] = [1.0, -1.0].map(|way| place(sun.origin + direction * way));
            assert!(near.z < far.z);
            assert!((near.truncate() - far.truncate()).length() < 1e-3);
            // Meters stay meters.
            let aside = sun.origin + direction.any_orthonormal_vector() * 3.0;
            assert!((place(aside).truncate().length() - 3.0).abs() < 1e-3);
        }
    }

    #[test]
    fn only_edits_of_holes_change_shadows() {
        let plain = Material::plain([0.5; 3], 0.5);
        let mut leaf = plain;
        leaf.images.cutoff = 0.5;
        let scene = |materials: [Material; 2], parameter: f32| {
            let mut scene = Scene::new("holes", |_| unreachable!(), |_| unreachable!());
            scene.materials = materials.to_vec();
            scene.graphs.parameters = vec![[parameter; 4]];
            scene
        };
        let old = scene([plain, leaf], 0.0);
        let red = Material {
            color: Vec3::X,
            ..plain
        };
        assert!(have_same_holes(&old, &scene([red, leaf], 1.0)));
        assert!(!have_same_holes(&old, &scene([leaf, leaf], 0.0)));
        let image = Images {
            cutoff: 0.9,
            ..leaf.images
        };
        let other = Material {
            images: image,
            ..leaf
        };
        assert!(!have_same_holes(&old, &scene([plain, other], 0.0)));
        let graph = Material { graph: 1, ..leaf };
        let old = scene([plain, graph], 0.0);
        assert!(have_same_holes(&old, &scene([red, graph], 0.0)));
        assert!(!have_same_holes(&old, &scene([plain, graph], 1.0)));
    }

    #[test]
    fn the_shader_can_be_read() {
        let source = gfx::full_source(&Graphs::default().shader_code(), &source());
        if let Err(error) = wgpu::naga::front::wgsl::parse_str(&source) {
            panic!("{}", error.emit_to_string(&source));
        }
    }
}
