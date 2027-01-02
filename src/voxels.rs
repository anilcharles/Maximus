//! Voxel Trees: distant leaves drawn as voxels the size of a pixel, instead of as triangles with holes. And
//! Simple Leaves, which light rays hit instead of the real ones, made from the same voxels: see `Patches`.
//!
//! Each mesh of leaves becomes a list of small parts of its surface, all equally large, with a color and a
//! direction. Any first part of that list is spread evenly over the whole plant. So each view takes as
//! many as it has pixels for, and the plant covers as much as its mesh would. One voxel is drawn as
//! one point, which every graphics card can do. The idea of drawing leaves that are smaller than
//! a pixel as voxels is from Nanite Foliage: https://dev.epicgames.com/documentation/en-us/unreal-engine/nanite-foliage

use std::{
    collections::{BTreeMap, HashMap},
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, channel},
    },
    thread,
};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::{BufferUsages as Usage, TextureFormat as Format};

use crate::{
    gfx,
    mesh::Mesh,
    model::{Image, decompress},
    profiler::Profiler,
    random::Random,
    scene::{Object, Scene},
    scene_data::{SceneData, StandIn},
    shadows::{self, CASCADES},
    visibility::{self, Visibility},
};

/// The camera and the parts of the sun's shadow. Must match `VOXEL_VIEWS` in voxels.wgsl.
const VIEWS: usize = 1 + CASCADES;
/// How many voxels are drawn together. Must match voxels.wgsl.
#[cfg(test)]
const CHUNK: u32 = 32;
/// The most chunks in each view. If more are wanted, every plant gets fewer. Must match voxels.wgsl.
const MOST_CHUNKS: u32 = 1 << 20;
/// How many voxels a mesh has at least and at most, at 16 bytes each.
const FEWEST: usize = 128;
const MOST: usize = 1 << 18;
/// How many voxels are made for each triangle.
const PER_TRIANGLE: usize = 2;
/// How many voxels are drawn for each pixel of surface. Some hide others, so one is too few.
/// Must match voxels.wgsl.
const PER_PIXEL: f32 = 1.5;
/// How many places tell how much of a mesh is holes.
const PROBES: usize = 1 << 14;
/// Images are read at no more than this size.
const IMAGE_SIZE: usize = 1024;

/// Must match `Voxel` in voxels.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Voxel {
    /// Within the box around the mesh, then how rough and metallic it is, a byte each.
    place: [u16; 3],
    surface: [u8; 2],
    /// Which way its triangle faces, and which way light sees it.
    facing: [i8; 2],
    normal: [i8; 2],
    /// The root of its color.
    color: [u8; 4],
}

/// Must match `VoxelMesh` in voxels.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshData {
    low: [f32; 3],
    first: u32,
    size: [f32; 3],
    count: u32,
    /// How much surface all of its voxels stand for.
    area: f32,
    two_sided: u32,
    padding: [u32; 2],
}

/// A mesh with the color and the surface image on it.
type Look = (usize, [Option<usize>; 2], u32);

/// What voxels are made from.
#[derive(Clone)]
pub struct Subject {
    mesh: Arc<Mesh>,
    images: [Option<Arc<Image>>; 2],
    cutoff: u32,
    two_sided: bool,
}

impl PartialEq for Subject {
    fn eq(&self, other: &Self) -> bool {
        let same = |(a, b): (&Option<Arc<Image>>, &Option<Arc<Image>>)| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        Arc::ptr_eq(&self.mesh, &other.mesh)
            && (self.cutoff, self.two_sided) == (other.cutoff, other.two_sided)
            && self.images.iter().zip(&other.images).all(same)
    }
}

struct Voxels {
    list: Vec<Voxel>,
    low: Vec3,
    size: Vec3,
    area: f32,
    /// How long the edges are that can be seen from the farthest away: the longest of each triangle, where
    /// large triangles count for more.
    edge: f32,
}

/// The colors of an image.
struct Texels {
    pixels: Vec<u8>,
    size: usize,
}

impl Texels {
    fn new(image: &Image) -> Self {
        let largest = image.size() as usize;
        let level = (largest.ilog2()).saturating_sub(IMAGE_SIZE.ilog2()) as usize;
        let size = largest >> level;
        Self {
            pixels: decompress(&image.levels[level], size),
            size,
        }
    }

    fn at(&self, [u, v]: [f32; 2]) -> [u8; 4] {
        let along =
            |part: f32| ((part.rem_euclid(1.0) * self.size as f32) as usize).min(self.size - 1);
        let first = (along(v) * self.size + along(u)) * 4;
        std::array::from_fn(|channel| self.pixels[first + channel])
    }
}

/// A direction as a place on an octahedron, which is how the shader reads it.
fn packed(direction: Vec3) -> [i8; 2] {
    let d = direction.normalize_or(Vec3::Y);
    let d = d / (d.x.abs() + d.y.abs() + d.z.abs());
    let fold = |a: f32, b: f32| (1.0 - b.abs()) * if a >= 0.0 { 1.0 } else { -1.0 };
    let place = match d.y >= 0.0 {
        true => [d.x, d.z],
        false => [fold(d.x, d.z), fold(d.z, d.x)],
    };
    place.map(|part| (part * 127.0).round() as i8)
}

fn unpacked(packed: [i8; 2]) -> Vec3 {
    let p = packed.map(|part| f32::from(part) / 127.0);
    let y = 1.0 - p[0].abs() - p[1].abs();
    let fold = (-y).max(0.0);
    let side = |p: f32| if p >= 0.0 { p - fold } else { p + fold };
    Vec3::new(side(p[0]), y, side(p[1])).normalize()
}

/// The place along a curve through all of a box, so that neighbours on it are neighbours in the box.
fn morton(place: [u16; 3]) -> u64 {
    let spread =
        |part: u16| (0..16).fold(0, |all, bit| all | u64::from(part >> bit & 1) << (bit * 3));
    spread(place[0]) | spread(place[1]) << 1 | spread(place[2]) << 2
}

/// The same things in another order: any first part of them is spread evenly over all.
fn spread_out<T: Copy>(sorted: &[T]) -> Vec<T> {
    let bits = sorted.len().next_power_of_two().trailing_zeros();
    if bits == 0 {
        return sorted.to_vec();
    }
    let places = (0..1u64 << bits).map(|i| (i.reverse_bits() >> (64 - bits)) as usize);
    places
        .filter_map(|place| sorted.get(place))
        .copied()
        .collect()
}

impl Voxels {
    fn new(subject: &Subject) -> Self {
        let mesh = &subject.mesh;
        let [low, high] = mesh.corners();
        let size = (high - low).max(Vec3::splat(1e-6));
        let [color, surface] =
            (subject.images.each_ref()).map(|image| image.as_ref().map(|image| Texels::new(image)));
        let cutoff = f32::from_bits(subject.cutoff) * 255.0;
        let triangles = mesh.indices.as_chunks::<3>().0;
        let corner = |number: u32| Vec3::from(mesh.vertices[number as usize].position);
        let across = |[a, b, c]: [u32; 3]| (corner(b) - corner(a)).cross(corner(c) - corner(a));
        let (mut all, mut edges) = (0.0, 0.0);
        let ends: Vec<f64> = (triangles.iter())
            .map(|triangle| {
                let area = f64::from(across(*triangle).length()) / 2.0;
                let [a, b, c] = triangle.map(corner);
                let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
                all += area;
                edges += area * f64::from(longest);
                all
            })
            .collect();
        let random = &mut Random::new(1);
        // Every sample stands for the same area. Those in holes are left out.
        let mut sample = |samples: usize| {
            let mut found = Vec::new();
            let mut index = 0;
            for number in 0..samples {
                let along =
                    (number as f64 + f64::from(random.between(0.0, 1.0))) * all / samples as f64;
                while index + 1 < ends.len() && ends[index] < along {
                    index += 1;
                }
                let triangle = triangles[index];
                let [mut u, mut v] = [random.between(0.0, 1.0), random.between(0.0, 1.0)];
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                let weights = [1.0 - u - v, u, v];
                let mix = |value: &dyn Fn(usize) -> f32| -> f32 {
                    let parts = triangle.iter().zip(weights);
                    parts
                        .map(|(&number, weight)| value(number as usize) * weight)
                        .sum()
                };
                let uv = match mesh.uvs.is_empty() {
                    true => [0.0; 2],
                    false => [0, 1].map(|axis: usize| mix(&|number| mesh.uvs[number][axis])),
                };
                let seen = color.as_ref().map_or([255; 4], |image| image.at(uv));
                if f32::from(seen[3]) < cutoff {
                    continue;
                }
                let values = surface.as_ref().map_or([255; 4], |image| image.at(uv));
                let axes = [0usize, 1, 2];
                let position = Vec3::from(axes.map(|i| mix(&|n| mesh.vertices[n].position[i])));
                let normal = Vec3::from(axes.map(|i| mix(&|n| mesh.vertices[n].normal[i])));
                let inside = ((position - low) / size).clamp(Vec3::ZERO, Vec3::ONE) * 65535.0;
                found.push(Voxel {
                    place: inside.to_array().map(|part| part.round() as u16),
                    // As in a glTF file: green is how rough and blue how metallic it is.
                    surface: [values[1], values[2]],
                    facing: packed(across(triangle)),
                    normal: packed(normal),
                    color: seen,
                });
            }
            found
        };
        if all <= 0.0 {
            return Self {
                list: Vec::new(),
                low,
                size,
                area: 0.0,
                edge: 0.0,
            };
        }
        let solid = sample(PROBES).len().max(1) as f32 / PROBES as f32;
        let wanted = (triangles.len() * PER_TRIANGLE).clamp(FEWEST, MOST);
        let samples = ((wanted as f32 / solid) as usize).min(MOST * 8);
        let mut list = sample(samples);
        list.sort_by_cached_key(|voxel| morton(voxel.place));
        let area = all as f32 * solid;
        Self {
            list: spread_out(&list),
            low,
            size,
            area,
            edge: (edges / all) as f32,
        }
    }

    /// The smallest pixels that they are drawn for. There are enough voxels then, and its triangles are at
    /// most two pixels long: blades of grass that are longer have shapes that can be seen.
    fn finest(&self) -> f32 {
        let enough = self.list.len() as f32 / PER_PIXEL;
        (self.area / enough.max(1.0)).sqrt().max(self.edge / 2.0)
    }
}

/// How an object looks, if voxels can show it.
fn look(scene: &Scene, object: &Object) -> Option<Look> {
    let material = &scene.materials[object.material];
    let mesh = &scene.meshes[object.mesh];
    let changes =
        (scene.changing_materials.iter()).any(|(changing, _)| *changing == object.material);
    let fits = (mesh.cutout || mesh.is_loose())
        && mesh.skin.is_empty()
        && !mesh.tiled
        && material.graph == 0
        && material.emission == 0.0
        && !material.see_through
        && !changes;
    let images = &material.images;
    fits.then_some((
        object.mesh,
        [images.color, images.surface],
        images.cutoff.to_bits(),
    ))
}

fn subject(scene: &Scene, (mesh, images, cutoff): Look) -> Subject {
    let used = |object: &&Object| look(scene, object) == Some((mesh, images, cutoff));
    let two_sided = |object: &Object| scene.materials[object.material].two_sided;
    Subject {
        mesh: scene.meshes[mesh].clone(),
        images: images.map(|image| scene.images.get(image?).cloned()),
        cutoff,
        two_sided: scene.meshes[mesh].two_sided
            || cutoff != 0
            || scene.objects.iter().find(used).is_some_and(two_sided),
    }
}

/// The most patches of a mesh.
const MOST_PATCHES: usize = 1 << 14;
/// How many triangles one patch stands for, if there are not too many.
const PER_PATCH: usize = 4;
/// Meshes with fewer triangles get as many patches, because larger ones would change their shape.
const FEWEST_PATCHES: usize = 1 << 11;

/// A mesh of leaves as rays of bounced light see it: few triangles without holes, which cover as much as
/// the leaves did. Each lies and is colored like the leaves around it.
pub struct Patches {
    /// Three for each patch.
    pub corners: Vec<[f32; 3]>,
    /// The color, and then which way it faces and which way light sees it. Must match rays.wgsl.
    pub looks: Vec<[u32; 2]>,
}

impl Patches {
    fn new(voxels: &Voxels, triangles: usize) -> Self {
        let mut sorted = voxels.list.clone();
        sorted.sort_by_cached_key(|voxel| morton(voxel.place));
        let count = (triangles / PER_PATCH).clamp(FEWEST_PATCHES.min(triangles), MOST_PATCHES);
        let count = count.min(sorted.len());
        let mut corners = Vec::with_capacity(count * 3);
        let mut looks = Vec::with_capacity(count);
        // An even triangle of this area has corners this far from its middle.
        let area = voxels.area / count.max(1) as f32;
        let reach = (area * 4.0 / (3.0 * 3.0f32.sqrt())).sqrt();
        let random = &mut Random::new(2);
        for number in 0..count {
            let at = |number: usize| number * sorted.len() / count;
            let near = &sorted[at(number)..at(number + 1)];
            let chosen = near[random.between(0.0, near.len() as f32) as usize % near.len()];
            let color: [u8; 4] = std::array::from_fn(|channel| {
                let all = near.iter().map(|voxel| u32::from(voxel.color[channel]));
                (all.sum::<u32>() / near.len() as u32) as u8
            });
            let inside = Vec3::from(chosen.place.map(f32::from)) / 65535.0;
            let middle = voxels.low + inside * voxels.size;
            let across = unpacked(chosen.facing).any_orthonormal_vector();
            let along = unpacked(chosen.facing).cross(across);
            let turn = random.between(0.0, TAU);
            for corner in 0..3 {
                let angle = turn + corner as f32 * TAU / 3.0;
                let place = middle + (across * angle.cos() + along * angle.sin()) * reach;
                corners.push(place.to_array());
            }
            let directions = [chosen.facing, chosen.normal];
            looks.push([bytemuck::cast(color), bytemuck::cast(directions)]);
        }
        Self { corners, looks }
    }
}

/// The meshes of leaves that rays find sooner as patches, each with what it is made from. They have the same
/// look wherever they are, and holes or very many triangles. Rays are as quick with other real leaves.
pub fn leaves(scene: &Scene) -> Vec<(usize, Subject)> {
    let mut looks: BTreeMap<usize, Option<Look>> = BTreeMap::new();
    for object in &scene.objects {
        let look = look(scene, object);
        let known = looks.entry(object.mesh).or_insert(look);
        if *known != look {
            *known = None;
        }
    }
    let looks = looks.into_values().flatten();
    looks
        .filter(|&(mesh, _, cutoff)| {
            cutoff != 0 || scene.meshes[mesh].indices.len() / 3 > MOST_PATCHES
        })
        .map(|look| (look.0, subject(scene, look)))
        .collect()
}

/// The patches of each of them, made on all cores.
pub fn patches(subjects: &[Subject]) -> Vec<Patches> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut made = Vec::new();
        loop {
            let number = next.fetch_add(1, Ordering::Relaxed);
            let Some(subject) = subjects.get(number) else {
                break made;
            };
            let triangles = subject.mesh.indices.len() / 3;
            made.push((number, Patches::new(&Voxels::new(subject), triangles)));
        }
    };
    let threads = thread::available_parallelism().map_or(1, usize::from);
    let mut all: Vec<_> = thread::scope(|scope| {
        let threads = threads.min(subjects.len());
        let all: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        (all.into_iter())
            .flat_map(|one| one.join().expect("making patches doesn't stop"))
            .collect()
    });
    all.sort_by_key(|(number, _)| *number);
    all.into_iter().map(|(_, patches)| patches).collect()
}

pub struct Inputs<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub scene: &'a Scene,
    pub data: &'a SceneData,
    pub formats: Vec<Format>,
    pub depth_format: Format,
    /// The shader for the G-buffer, as this scene needs it.
    pub source: String,
    pub frame_buffer: &'a wgpu::Buffer,
    pub visibility: &'a Visibility,
}

struct Bindings {
    choose: wgpu::BindGroup,
    camera: wgpu::BindGroup,
    sun: [wgpu::BindGroup; CASCADES],
}

/// What was made from a mesh. `None` while a thread works on it.
struct Known {
    subject: Subject,
    voxels: Option<Arc<Voxels>>,
}

/// All voxels on the graphics card.
struct Lists {
    voxels: wgpu::Buffer,
    meshes: wgpu::Buffer,
    /// For each of `known`.
    stand_ins: Vec<StandIn>,
}

pub struct VoxelTrees {
    choose: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    camera: wgpu::RenderPipeline,
    sun: wgpu::RenderPipeline,
    draws: wgpu::Buffer,
    chunks: wgpu::Buffer,
    known: Vec<Known>,
    /// Which of `known` each look is.
    looks: HashMap<Look, usize>,
    news: Option<Receiver<(Subject, Voxels)>>,
    /// What was made from `known` for the graphics card. `None` if that changed.
    lists: Option<Lists>,
    bindings: Option<Bindings>,
    object_count: u32,
}

/// Four numbers for the draw of each view. The first is how many voxels all of its chunks have. Graphics
/// cards draw many small instances slowly, so this is a single one.
const EMPTY: [[u32; 4]; VIEWS] = [[0, 1, 0, 0]; VIEWS];
/// What follows them: how many chunks each view wanted in the last frame, and wants in this one.
const WANTED: [[u32; VIEWS]; 2] = [[0; VIEWS]; 2];

impl VoxelTrees {
    pub fn new(inputs: &Inputs) -> Self {
        let device = inputs.device;
        let module = gfx::shader(device, "voxels", &inputs.source);
        let mut new = Self {
            choose: gfx::compute_pipeline(device, "choose voxels", &module, "choose"),
            finish: gfx::compute_pipeline(device, "count voxels", &module, "finish"),
            camera: pipeline(inputs, &module, true),
            sun: pipeline(inputs, &module, false),
            draws: gfx::buffer(
                device,
                "voxel draws",
                &[EMPTY.as_flattened(), WANTED.as_flattened()].concat(),
                Usage::STORAGE | Usage::INDIRECT | Usage::COPY_DST | Usage::COPY_SRC,
            ),
            chunks: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("voxel chunks"),
                size: u64::from(MOST_CHUNKS) * VIEWS as u64 * 8,
                usage: Usage::STORAGE,
                mapped_at_creation: false,
            }),
            known: Vec::new(),
            looks: HashMap::new(),
            news: None,
            lists: None,
            bindings: None,
            object_count: 0,
        };
        new.scene_changed(inputs);
        new
    }

    /// Call when the G-buffer has another format.
    pub fn replace_pipelines(&mut self, inputs: &Inputs) {
        let module = gfx::shader(inputs.device, "voxels", &inputs.source);
        self.camera = pipeline(inputs, &module, true);
        self.bindings = None;
    }

    /// Call after every edit. Voxels of what didn't change are kept.
    pub fn scene_changed(&mut self, inputs: &Inputs) {
        let scene = inputs.scene;
        let mut old: Vec<_> = std::mem::take(&mut self.known)
            .into_iter()
            .map(Some)
            .collect();
        let mut is_same = true;
        self.looks.clear();
        for look in scene
            .objects
            .iter()
            .filter_map(|object| look(scene, object))
        {
            if self.looks.contains_key(&look) {
                continue;
            }
            self.looks.insert(look, self.known.len());
            let subject = subject(scene, look);
            let is_it = |known: &Option<Known>| {
                known.as_ref().is_some_and(|known| known.subject == subject)
            };
            let place = old.iter().position(is_it);
            is_same &= place == Some(self.known.len());
            let kept = place.and_then(|place| old[place].take());
            self.known.push(kept.unwrap_or(Known {
                subject,
                voxels: None,
            }));
        }
        if !is_same || self.known.len() != old.len() {
            self.lists = None;
        }
        self.bind(inputs);
    }

    /// Makes the voxels that are missing, in the background or now.
    pub fn prepare(&mut self, inputs: &Inputs, wait: bool) {
        let mut changed = false;
        loop {
            if let Some(news) = &self.news {
                let (subject, voxels) = match wait {
                    true => news.recv().expect("making voxels doesn't stop"),
                    false => match news.try_recv() {
                        Ok(made) => made,
                        Err(_) => break,
                    },
                };
                self.news = None;
                let voxels = Arc::new(voxels);
                // Two images of a scene can be the same one, and then this is there twice.
                for known in &mut self.known {
                    if known.subject == subject {
                        known.voxels = Some(voxels.clone());
                        self.lists = None;
                        changed = true;
                    }
                }
            }
            let Some(next) = self.known.iter().find(|known| known.voxels.is_none()) else {
                break;
            };
            let subject = next.subject.clone();
            let (sender, news) = channel();
            self.news = Some(news);
            thread::spawn(move || {
                let voxels = Voxels::new(&subject);
                // Nobody listens any more once the window is closed.
                let _ = sender.send((subject, voxels));
            });
        }
        if changed || self.bindings.is_none() {
            self.bind(inputs);
        }
    }

    /// False while voxels are still made in the background.
    pub fn is_ready(&self) -> bool {
        self.known.iter().all(|known| known.voxels.is_some())
    }

    fn lists(&self, device: &wgpu::Device) -> Lists {
        let mut voxels: Vec<Voxel> = Vec::new();
        let most = device.limits().max_storage_buffer_binding_size as usize / size_of::<Voxel>();
        let mut ready = Vec::new();
        let mut meshes = Vec::new();
        for known in &self.known {
            let made = known.voxels.as_ref();
            let made =
                made.filter(|made| !made.list.is_empty() && voxels.len() + made.list.len() <= most);
            let Some(made) = made else {
                ready.push(StandIn::zeroed());
                continue;
            };
            meshes.push(MeshData {
                low: made.low.to_array(),
                first: voxels.len() as u32,
                size: made.size.to_array(),
                count: made.list.len() as u32,
                area: made.area,
                two_sided: u32::from(known.subject.two_sided),
                padding: [0; 2],
            });
            voxels.extend(&made.list);
            ready.push(StandIn {
                center: (made.low + made.size * 0.5).to_array(),
                radius: made.size.length() * 0.5,
                voxels: meshes.len() as u32,
                finest: made.finest(),
                ..StandIn::zeroed()
            });
        }
        Lists {
            voxels: gfx::buffer(device, "voxels", &voxels, Usage::STORAGE),
            meshes: gfx::buffer(device, "voxel meshes", &meshes, Usage::STORAGE),
            stand_ins: ready,
        }
    }

    fn bind(&mut self, inputs: &Inputs) {
        let Inputs { device, data, .. } = *inputs;
        let lists = self.lists.take().unwrap_or_else(|| self.lists(device));
        let stand_ins: Vec<StandIn> = (inputs.scene.objects.iter())
            .map(|object| {
                let place = look(inputs.scene, object).and_then(|look| self.looks.get(&look));
                place.map_or(StandIn::zeroed(), |place| lists.stand_ins[*place])
            })
            .collect();
        data.set_voxels(inputs.queue, &stand_ins);
        self.object_count = data.object_count;
        let shared = [
            (0, inputs.frame_buffer.as_entire_binding()),
            (1, data.objects.as_entire_binding()),
            (2, data.stand_ins.as_entire_binding()),
            (3, lists.meshes.as_entire_binding()),
        ];
        let drawing = |pipeline: &wgpu::RenderPipeline, view: usize, more: &[_]| {
            let own = [
                (5, lists.voxels.as_entire_binding()),
                (6, self.chunks.as_entire_binding()),
                (7, inputs.visibility.view(view)),
            ];
            let all = [&shared[..], &own, more].concat();
            gfx::bind(device, &pipeline.get_bind_group_layout(0), &all)
        };
        self.bindings = Some(Bindings {
            choose: gfx::bind(
                device,
                &self.choose.get_bind_group_layout(0),
                &[
                    &shared[..],
                    &[
                        (8, inputs.visibility.views()),
                        (9, self.draws.as_entire_binding()),
                        (10, self.chunks.as_entire_binding()),
                    ],
                ]
                .concat(),
            ),
            camera: drawing(
                &self.camera,
                visibility::CAMERA,
                &[(4, data.materials.as_entire_binding())],
            ),
            sun: std::array::from_fn(|part| drawing(&self.sun, part + 1, &[])),
        });
        self.lists = Some(lists);
    }

    /// Finds what each view draws as voxels in this frame.
    pub fn choose(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let Some(bindings) = &self.bindings else {
            return;
        };
        queue.write_buffer(&self.draws, 0, bytemuck::cast_slice(&EMPTY));
        let finish = gfx::bind(
            device,
            &self.finish.get_bind_group_layout(0),
            &[(9, self.draws.as_entire_binding())],
        );
        let name = "choose voxels";
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(name),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute(name)),
        });
        pass.set_pipeline(&self.choose);
        pass.set_bind_group(0, &bindings.choose, &[]);
        pass.dispatch_workgroups(self.object_count.div_ceil(64), 1, 1);
        pass.set_pipeline(&self.finish);
        pass.set_bind_group(0, &finish, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// Draws them into the G-buffer.
    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        if let Some(bindings) = &self.bindings {
            pass.set_pipeline(&self.camera);
            pass.set_bind_group(0, &bindings.camera, &[]);
            pass.draw_indirect(&self.draws, visibility::CAMERA as u64 * 16);
        }
    }

    /// Draws them into a part of the sun's shadow.
    pub fn draw_shadow(&self, pass: &mut wgpu::RenderPass, part: usize) {
        if let Some(bindings) = &self.bindings {
            pass.set_pipeline(&self.sun);
            pass.set_bind_group(0, &bindings.sun[part], &[]);
            pass.draw_indirect(&self.draws, (part as u64 + 1) * 16);
        }
    }

    /// How many chunks each view had in the last frame.
    #[cfg(test)]
    pub fn counts(&self, gpu: &crate::gpu::Gpu) -> [u32; VIEWS] {
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: self.draws.size(),
            usage: Usage::MAP_READ | Usage::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.draws, 0, &readback, 0, readback.size());
        gpu.queue.submit([encoder.finish()]);
        let numbers: Vec<u32> = bytemuck::pod_collect_to_vec(&gpu.read_buffer(&readback).unwrap());
        std::array::from_fn(|view| numbers[view * 4] / CHUNK)
    }
}

fn pipeline(inputs: &Inputs, module: &wgpu::ShaderModule, is_camera: bool) -> wgpu::RenderPipeline {
    let targets: Vec<_> = (inputs.formats.iter())
        .map(|format| Some((*format).into()))
        .collect();
    let (vertex, format, compare) = match is_camera {
        true => (
            "vs_camera",
            inputs.depth_format,
            wgpu::CompareFunction::Greater,
        ),
        false => ("vs_sun", shadows::FORMAT, wgpu::CompareFunction::Less),
    };
    (inputs.device).create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("voxels"),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::PointList,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(true),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: is_camera.then(|| wgpu::FragmentState {
            module,
            entry_point: Some("fs_camera"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    /// A plate of 2 x 2 meters, in many squares.
    fn plate() -> Mesh {
        let side = 40;
        let at = |i: u32| i as f32 / side as f32 * 2.0 - 1.0;
        let points = (0..=side).flat_map(|z| (0..=side).map(move |x| (x, z)));
        let points = points.map(|(x, z)| (Vec3::new(at(x), 0.0, at(z)), Vec3::Y));
        let squares = (0..side).flat_map(|z| (0..side).map(move |x| z * (side + 1) + x));
        let corners =
            squares.flat_map(|a| [a, a + side + 1, a + 1, a + 1, a + side + 1, a + side + 2]);
        let mut mesh = Mesh::new(points, corners.collect(), None);
        mesh.cutout = true;
        mesh
    }

    fn voxels(mesh: Mesh) -> Voxels {
        Voxels::new(&Subject {
            mesh: Arc::new(mesh),
            images: [None, None],
            cutoff: 0,
            two_sided: true,
        })
    }

    #[test]
    fn voxels_stand_for_the_whole_surface() {
        let voxels = voxels(plate());
        assert!((voxels.area - 4.0).abs() < 0.01, "{}", voxels.area);
        assert!(voxels.list.len() >= FEWEST);
        // Its squares are 5 cm wide, and two pixels cover the longest edge.
        let edge = 0.05 * 2.0f32.sqrt();
        assert!((voxels.finest() - edge / 2.0).abs() < 1e-4);
        assert!(voxels.finest().powi(2) * voxels.list.len() as f32 >= 4.0 * PER_PIXEL);
    }

    #[test]
    fn the_first_voxels_are_spread_evenly() {
        let voxels = voxels(plate());
        for count in [64, 300, 2000] {
            // A quarter of them is in each quarter of the plate.
            let mut quarters = [0; 4];
            for voxel in &voxels.list[..count] {
                let side = |part: u16| usize::from(part > 32767);
                quarters[side(voxel.place[0]) * 2 + side(voxel.place[2])] += 1;
            }
            let fair = count as i32 / 4;
            assert!(
                quarters
                    .iter()
                    .all(|found| (found - fair).abs() <= 4 + fair / 10),
                "{quarters:?}"
            );
        }
    }

    #[test]
    fn patches_cover_as_much_as_the_leaves() {
        let voxels = voxels(plate());
        let patches = Patches::new(&voxels, 3200);
        let triangles = patches.corners.as_chunks::<3>().0;
        assert_eq!((triangles.len(), patches.looks.len()), (2048, 2048));
        let area = triangles.iter().map(|triangle| {
            let [a, b, c] = triangle.map(Vec3::from);
            let across = (b - a).cross(c - a);
            // They lie like the plate.
            assert!(across.normalize().y.abs() > 0.99);
            across.length() / 2.0
        });
        assert!((area.sum::<f32>() - voxels.area).abs() < 0.01);
    }

    #[test]
    fn nothing_is_lost_by_spreading_out() {
        for count in [0, 1, 2, 5, 64, 1000] {
            let mut order = spread_out(&(0..count).collect::<Vec<_>>());
            order.sort_unstable();
            assert!(order.into_iter().eq(0..count));
        }
    }

    #[test]
    fn directions_survive_packing() {
        for number in 0..200 {
            let direction = Random::new(number).direction();
            let angle = unpacked(packed(direction)).dot(direction).min(1.0).acos();
            assert!(angle < 2.0 * PI / 180.0, "{direction}");
        }
    }
}
