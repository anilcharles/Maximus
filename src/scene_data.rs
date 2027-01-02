//! A scene's data on the graphics card.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4, vec3};
use wgpu::{BufferUsages as Usage, TextureFormat as Format};

use crate::{
    cloth::Breeze,
    gfx, instancing,
    mesh::Mesh,
    model::{Image, decompress},
    scene::{Beam, Images, Light, Material, Object, Scene},
    settings::Settings,
    skinning::Skinning,
    streaming::{self, Geometry, Streaming},
    tracks::Map,
    virtual_textures::{self, VirtualTextures, is_compressed},
};

/// Must match `Object` in common.wgsl. The transforms are stored as rows.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ObjectData {
    model: [Vec4; 3],
    previous_model: [Vec4; 3],
    material: u32,
    mesh: u32,
    batch: u32,
    tiled: u32,
    sway: f32,
    clear: f32,
    /// How many vertices after each one it is as it was in the previous frame. 0 if it doesn't bend.
    before: u32,
    random: f32,
}

/// What can be drawn instead of an object's mesh. Must match `StandIn` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct StandIn {
    /// A ball around what its voxels are made from.
    pub center: [f32; 3],
    pub radius: f32,
    /// Which of `Impostors`, and which voxels, counted from 1. 0 is none.
    pub impostor: u32,
    pub voxels: u32,
    /// The smallest pixels that they are drawn for, without its scale. See `finest` in voxels.rs.
    pub finest: f32,
    pub padding: u32,
}

/// Must match `Decal` in decal.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalData {
    model: [Vec4; 3],
    inverse: [Vec4; 3],
    up: [f32; 3],
    material: u32,
}

/// Must match `Material` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialData {
    color: [f32; 3],
    roughness: f32,
    metallic: f32,
    emission: f32,
    images: [u32; 2],
    dull: f32,
    graph: u32,
    parameters: u32,
    scatter: f32,
}

/// Must match `Light` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightData {
    position: [f32; 3],
    range: f32,
    color: [f32; 3],
    size: f32,
    direction: [f32; 3],
    kind: u32,
    side: [f32; 3],
    half_height: f32,
}

/// Where a mesh is in the shared buffers.
#[derive(Clone)]
pub struct MeshRange {
    /// The full mesh first, then its simpler versions, with how far each is from the full one. See
    /// `Repeated` for those that are drawn from parts.
    pub lods: Vec<(Range<u32>, f32)>,
    pub vertices: Range<u32>,
    pub cutout: bool,
    /// A ball around the mesh.
    pub center: Vec3,
    pub radius: f32,
    /// The most detailed version that is on the graphics card, see streaming.rs. The ones before it
    /// in `lods` are that one too.
    pub finest: usize,
    /// Bones move it. Behind its vertices are the same ones as they were in the previous frame.
    pub is_posed: bool,
    /// Counts how often they moved it, to notice that it looks different.
    pub pose: u64,
    pub repeated: Option<Repeated>,
}

/// A mesh that is drawn as copies of its parts when it is close. See instancing.rs.
#[derive(Clone)]
pub struct Repeated {
    /// How many of its versions are made of parts. In `MeshRange::lods`, those are the first one that
    /// is whole instead, for everything that can't draw copies.
    pub lods: usize,
    pub parts: Vec<RepeatedPart>,
}

#[derive(Clone)]
pub struct RepeatedPart {
    /// As many as `Repeated::lods`.
    pub lods: Vec<Range<u32>>,
    pub first_vertex: u32,
    pub places: Vec<[Vec4; 3]>,
}

impl Repeated {
    /// What to draw, for every part of the first version, then of the next: the indices, the first
    /// vertex and how many copies.
    pub fn draws(&self) -> impl Iterator<Item = (Range<u32>, u32, usize)> {
        (0..self.lods).flat_map(move |lod| {
            let parts = self.parts.iter();
            parts.map(move |part| (part.lods[lod].clone(), part.first_vertex, part.places.len()))
        })
    }
}

/// What of the meshes is in the graphics card's memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Keeping {
    #[default]
    Everything,
    /// Detailed versions only near the camera. See streaming.rs.
    Near,
    /// Repeated parts only once. See instancing.rs.
    Once,
}

impl Keeping {
    pub fn of(settings: &Settings) -> Self {
        if settings.has("streaming") {
            Self::Near
        } else if settings.has("hierarchicalinstancing") {
            Self::Once
        } else {
            Self::Everything
        }
    }
}

/// About as many triangles as eight clusters. Choosing clusters of anything simpler is not worth it.
const SIMPLE: u32 = 1024;

impl MeshRange {
    /// How far the first version with few triangles is from the full mesh, or the simplest if none
    /// has: leaves can't get as simple as a rock.
    pub fn simple_error(&self) -> f32 {
        // Clusters can't bend.
        if self.is_posed {
            return 0.0;
        }
        let simple = |(indices, _): &&(Range<u32>, f32)| indices.len() as u32 <= SIMPLE * 3;
        match (self.lods.iter().find(simple), self.lods.last()) {
            (Some((_, error)), _) => *error,
            // Clusters also leave out what is hidden, which is worth it nearby.
            (None, Some((_, error))) => error.max(self.radius * 0.001),
            (None, None) => 0.0,
        }
    }
}

/// Neighbouring objects with the same mesh, which are drawn together.
#[derive(PartialEq)]
pub struct Batch {
    pub mesh: usize,
    pub objects: Range<u32>,
    pub two_sided: bool,
    pub cutout: bool,
    /// See `MeshRange`.
    pub is_posed: bool,
    /// The graph that the materials of all its objects share, or 0.
    pub graph: u32,
}

/// What `SceneData::edit` had to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    /// All buffers are still the same ones.
    Kept,
    /// Something was added or removed, or has another mesh. The buffers of objects, materials and
    /// lights are new ones, and the images can be, so whatever was bound to them has to be bound again.
    Replaced,
    /// A mesh or an image was changed, added or removed. All buffers are new ones.
    ReplacedMeshes,
}

/// The meshes of what is see-through. Glass is always drawn as a whole mesh.
fn see_through(scene: &Scene) -> impl Iterator<Item = usize> {
    (scene.objects.iter())
        .filter(|object| scene.materials[object.material].see_through)
        .map(|object| object.mesh)
}

/// The repeated parts of meshes, so that an edit doesn't look for them again.
#[derive(Default)]
struct Repeats(Vec<(Arc<Mesh>, Option<Arc<instancing::Repeats>>)>);

impl Repeats {
    /// They stay while path tracing has whole meshes, as it ends with the same scene.
    fn forget_others(&mut self, scene: &Scene) {
        let shown: HashSet<_> = scene.meshes.iter().map(Arc::as_ptr).collect();
        (self.0).retain(|(mesh, _)| shown.contains(&Arc::as_ptr(mesh)));
    }

    /// Those of each mesh of the scene. Forgets meshes that aren't in it.
    fn find(&mut self, scene: &Scene) -> Vec<Option<Arc<instancing::Repeats>>> {
        let old: HashMap<_, _> = (self.0.drain(..))
            .map(|(mesh, found)| (Arc::as_ptr(&mesh), (mesh, found)))
            .collect();
        let known = |mesh: &Arc<Mesh>| old.get(&Arc::as_ptr(mesh)).map(|(_, found)| found.clone());
        let new = scene.meshes.iter().filter(|mesh| known(mesh).is_none());
        let mut new = instancing::Repeats::find_all(new.map(|mesh| &**mesh)).into_iter();
        let all: Vec<_> = (scene.meshes.iter())
            .map(|mesh| {
                known(mesh)
                    .unwrap_or_else(|| new.next().expect("one for each new mesh").map(Arc::new))
            })
            .collect();
        self.0 = (scene.meshes.iter().cloned()).zip(all.clone()).collect();
        let mut all = all;
        for mesh in see_through(scene) {
            all[mesh] = None;
        }
        all
    }
}

/// The scene on the graphics card.
pub struct SceneData {
    pub vertices: wgpu::Buffer,
    /// What bends the characters, if there are some.
    skinning: Option<Skinning>,
    pub indices: wgpu::Buffer,
    /// Where each vertex is on the images of its material.
    pub uvs: wgpu::Buffer,
    /// Every image, read as colors and as plain numbers. Small ones until `load_images` is called.
    pub colors: wgpu::TextureView,
    pub values: wgpu::TextureView,
    pub image_sampler: wgpu::Sampler,
    /// The parts of larger images that can be seen, if that was asked for.
    pub virtual_textures: Option<VirtualTextures>,
    /// The most pixels on each side of `colors` and `values`.
    largest_image: u32,
    pub objects: wgpu::Buffer,
    /// A `StandIn` for each object.
    pub stand_ins: wgpu::Buffer,
    /// A copy of them, because impostors and voxels each know only their part.
    stand_in_copy: RefCell<Vec<StandIn>>,
    pub materials: wgpu::Buffer,
    /// The settings of materials with nodes.
    pub parameters: wgpu::Buffer,
    /// What is pressed into soft ground.
    pub tracks: Map,
    pub lights: wgpu::Buffer,
    pub meshes: Vec<MeshRange>,
    pub batches: Vec<Batch>,
    /// How many are in `batches`. Those that are see-through come after them in `objects`.
    pub object_count: u32,
    pub light_count: u32,
    pub decals: wgpu::Buffer,
    pub decal_count: u32,
    pub waters: wgpu::Buffer,
    pub water_count: u32,
    /// Which meshes are whole, if not all of them have to be.
    streaming: Option<Streaming>,
    /// How the next `edit` should keep meshes, and how they are kept now.
    keeping: [Keeping; 2],
    /// What was found in each of `sources`, if anything was looked for.
    repeats: Repeats,
    material_count: usize,
    parameter_count: usize,
    /// What `vertices` and `indices`, and the images, were made from.
    sources: Vec<Arc<Mesh>>,
    image_sources: Vec<Arc<Image>>,
    /// The objects that need new data on every frame.
    moving: Vec<usize>,
    /// A copy of `objects`, so that everything that changed can be sent at once.
    object_copy: Vec<ObjectData>,
    lights_move: bool,
}

/// The first three rows of a transform. The fourth is always 0, 0, 0, 1.
pub fn rows(transform: Mat4) -> [Vec4; 3] {
    [transform.row(0), transform.row(1), transform.row(2)]
}

impl ObjectData {
    /// Something that isn't in the scene.
    pub fn new(place: Mat4, material: usize) -> Self {
        Self {
            sway: 0.0,
            clear: 0.0,
            before: 0,
            random: 0.5,
            model: rows(place),
            previous_model: rows(place),
            material: material as u32,
            mesh: 0,
            batch: 0,
            tiled: 0,
        }
    }
}

/// Where an object is, and where it was. Keys and functions take a while to ask, so never twice
/// for the same time.
fn models(object: &Object, time: f32, previous_time: f32) -> [[Vec4; 3]; 2] {
    let model = rows(object.transform_at(time));
    let previous = match object.motion.is_some() && previous_time != time {
        true => rows(object.transform_at(previous_time)),
        false => model,
    };
    [model, previous]
}

fn object_data(
    scene: &Scene,
    meshes: &[MeshRange],
    batches: &[Batch],
    index: usize,
    time: f32,
    previous_time: f32,
) -> ObjectData {
    let object = &scene.objects[index];
    let mesh = &meshes[object.mesh];
    let [model, previous_model] = models(object, time, previous_time);
    ObjectData {
        model,
        previous_model,
        material: object.material as u32,
        mesh: object.mesh as u32,
        // What is see-through is in none.
        batch: match scene.materials[object.material].see_through {
            true => u32::MAX,
            false => batches.partition_point(|batch| batch.objects.end <= index as u32) as u32,
        },
        tiled: u32::from(scene.meshes[object.mesh].tiled)
            | u32::from(object.motion.is_some() || mesh.is_posed) << 1,
        sway: object.sway,
        clear: object.clear,
        before: if mesh.is_posed {
            mesh.vertices.len() as u32
        } else {
            0
        },
        random: object.random,
    }
}

fn water_data(scene: &Scene, time: f32, previous_time: f32) -> Vec<ObjectData> {
    let waters = scene.waters.iter().map(|water| {
        let [model, previous_model] = models(water, time, previous_time);
        ObjectData {
            model,
            previous_model,
            sway: water.sway,
            clear: water.clear,
            ..ObjectData::new(Mat4::IDENTITY, water.material)
        }
    });
    waters.collect()
}

fn decal_data(scene: &Scene, time: f32) -> Vec<DecalData> {
    let decals = scene.decals.iter().map(|decal| {
        let model = decal.transform_at(time);
        DecalData {
            model: rows(model),
            inverse: rows(model.inverse()),
            up: model.y_axis.truncate().normalize_or_zero().to_array(),
            material: decal.material as u32,
        }
    });
    decals.collect()
}

fn light_data(scene: &Scene, time: f32) -> Vec<LightData> {
    scene
        .lights
        .iter()
        .map(|light| light.at(time))
        .map(|light| {
            let (kind, side, half_height) = match light.beam {
                Beam::AllAround => (0, Vec3::ZERO, 0.0),
                Beam::Cone { angle, softness } => {
                    let edge = (angle * 0.5).cos();
                    let full = (angle * 0.5 * (1.0 - softness)).cos();
                    let steep = 1.0 / (full - edge).max(1e-7);
                    (1, vec3(steep, -edge * steep, edge), 0.0)
                }
                Beam::Rectangle { width, height } => {
                    (2, light.turn * Vec3::X * (width * 0.5), height * 0.5)
                }
            };
            LightData {
                position: light.position.to_array(),
                range: light.range,
                color: light.color.to_array(),
                size: light.size,
                direction: (light.turn * Vec3::NEG_Z).to_array(),
                kind,
                side: side.to_array(),
                half_height,
            }
        })
        .collect()
}

fn image_numbers(material: &Material) -> [u32; 2] {
    let images = &material.images;
    let number = |image: Option<usize>| image.map_or(0, |image| image as u32 + 1);
    let byte = |part: f32| (part.clamp(0.0, 1.0) * 255.0) as u32;
    // Light that gets around inside doesn't come out on the other side.
    let through = if material.scatter > 0.0 {
        0.0
    } else {
        material.translucent
    };
    let (cutoff, translucent) = (byte(images.cutoff), byte(through));
    [
        number(images.color) | number(images.normal) << 16,
        number(images.surface) | cutoff << 16 | translucent << 24,
    ]
}

/// A material that is only its images: they are multiplied with 1.
pub fn plain_images(device: &wgpu::Device, images: Images) -> wgpu::Buffer {
    let material = Material {
        metallic: 1.0,
        images,
        ..Material::plain([1.0; 3], 1.0)
    };
    let data = MaterialData {
        color: [1.0; 3],
        roughness: 1.0,
        metallic: 1.0,
        images: image_numbers(&material),
        ..MaterialData::zeroed()
    };
    gfx::buffer(device, "plain images", &[data], Usage::STORAGE)
}

fn material_data(scene: &Scene, time: f32) -> Vec<MaterialData> {
    scene
        .materials_at(time)
        .iter()
        .map(|material| MaterialData {
            color: material.color.to_array(),
            roughness: material.roughness,
            metallic: material.metallic,
            emission: material.emission,
            images: image_numbers(material),
            // In the steps of `pack_leaf` in common.wgsl, so that the denoiser finds the same.
            dull: (material.dull * 15.0).round() / 15.0,
            graph: material.graph,
            parameters: material.parameters,
            scatter: material.scatter,
        })
        .collect()
}

fn batches(scene: &Scene, meshes: &[MeshRange]) -> Vec<Batch> {
    let mut batches = Vec::new();
    let cutout = |object: &Object| scene.materials[object.material].is_cut_out();
    let graph = |object: &Object| scene.materials[object.material].graph;
    let two_sided = |object: &Object| {
        scene.meshes[object.mesh].two_sided || scene.materials[object.material].two_sided
    };
    let same = |a: &Object, b: &Object| {
        a.mesh == b.mesh && cutout(a) == cutout(b) && two_sided(a) == two_sided(b)
    };
    for group in scene.objects[..scene.solid_count()].chunk_by(same) {
        let first = batches.last().map_or(0, |batch: &Batch| batch.objects.end);
        batches.push(Batch {
            mesh: group[0].mesh,
            objects: first..first + group.len() as u32,
            two_sided: two_sided(&group[0]),
            cutout: cutout(&group[0]),
            is_posed: meshes[group[0].mesh].is_posed,
            graph: if group.iter().all(|object| graph(object) == graph(&group[0])) {
                graph(&group[0])
            } else {
                0
            },
        });
    }
    batches
}

/// Replaces what a buffer starts with.
fn write<T: Pod>(queue: &wgpu::Queue, buffer: &wgpu::Buffer, data: &[T]) {
    queue.write_buffer(buffer, 0, bytemuck::cast_slice(data));
}

/// The buffers that depend on how much is in the scene.
struct Changing {
    objects: wgpu::Buffer,
    stand_ins: wgpu::Buffer,
    materials: wgpu::Buffer,
    parameters: wgpu::Buffer,
    lights: wgpu::Buffer,
    decals: wgpu::Buffer,
    waters: wgpu::Buffer,
    object_copy: Vec<ObjectData>,
}

impl Changing {
    fn new(
        device: &wgpu::Device,
        scene: &Scene,
        meshes: &[MeshRange],
        batches: &[Batch],
        time: f32,
    ) -> Self {
        let usage = Usage::STORAGE | Usage::COPY_DST;
        let object_copy: Vec<_> = (0..scene.objects.len())
            .map(|index| object_data(scene, meshes, batches, index, time, time))
            .collect();
        Self {
            objects: gfx::buffer(device, "objects", &object_copy, usage),
            stand_ins: gfx::buffer(
                device,
                "stand-ins",
                &vec![StandIn::zeroed(); object_copy.len()],
                usage,
            ),
            materials: gfx::buffer(device, "materials", &material_data(scene, time), usage),
            parameters: gfx::buffer(device, "parameters", &scene.graphs.parameters, usage),
            lights: gfx::buffer(device, "lights", &light_data(scene, time), usage),
            decals: gfx::buffer(device, "decals", &decal_data(scene, time), usage),
            waters: gfx::buffer(device, "waters", &water_data(scene, time, time), usage),
            object_copy,
        }
    }
}

impl SceneData {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Self {
        let Geometry {
            vertices,
            uvs,
            indices,
            meshes,
            streaming,
        } = Geometry::new(device, queue, scene, Keeping::Everything, &[]);
        let largest_image = virtual_textures::TILE;
        let [colors, values] = upload_images(device, queue, &scene.images, largest_image);
        let skinning = Skinning::new(device, scene, &vertices, &meshes, None);
        let batches = batches(scene, &meshes);
        let Changing {
            objects,
            stand_ins,
            materials,
            parameters,
            lights,
            decals,
            waters,
            object_copy,
        } = Changing::new(device, scene, &meshes, &batches, 0.0);
        Self {
            vertices,
            skinning,
            indices,
            uvs,
            colors,
            values,
            virtual_textures: None,
            largest_image,
            stand_ins,
            stand_in_copy: RefCell::new(vec![StandIn::zeroed(); object_copy.len()]),
            image_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("images"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: virtual_textures::ANISOTROPY,
                ..Default::default()
            }),
            tracks: Map::new(device, scene.graphs.soft),
            objects,
            materials,
            parameters,
            lights,
            decals,
            decal_count: scene.decals.len() as u32,
            waters,
            water_count: scene.waters.len() as u32,
            meshes,
            batches,
            streaming,
            keeping: [Keeping::Everything; 2],
            repeats: Repeats::default(),
            object_count: scene.solid_count() as u32,
            light_count: scene.lights.len() as u32,
            moving: scene.moving(),
            material_count: scene.materials.len(),
            parameter_count: scene.graphs.parameters.len(),
            sources: scene.meshes.clone(),
            image_sources: scene.images.clone(),
            object_copy,
            lights_move: scene.lights.iter().any(Light::changes),
        }
    }

    /// True if the scene is a version of the one that is already here, and not another one.
    pub fn shares_meshes_with(&self, scene: &Scene) -> bool {
        (self.sources.iter()).any(|known| scene.meshes.iter().any(|mesh| Arc::ptr_eq(known, mesh)))
    }

    /// True if the scene is made of the meshes that are already here.
    fn has_meshes_of(&self, scene: &Scene) -> bool {
        self.sources.len() == scene.meshes.len()
            && (self.sources.iter().zip(&scene.meshes)).all(|(a, b)| Arc::ptr_eq(a, b))
            && self.has_characters_of(scene)
    }

    /// Writes only the points of the meshes that changed, if they have the same triangles as before, such as
    /// terrain below a brush. Everything else would take far too long for each frame. Returns false if
    /// anything else is different.
    fn write_shaped(&mut self, queue: &wgpu::Queue, scene: &Scene) -> bool {
        // Something else is different then, such as glass that can't be drawn from copies.
        if self.has_meshes_of(scene)
            || self.keeping[0] != self.keeping[1]
            || self.streaming.is_some()
            || self.sources.len() != scene.meshes.len()
            || see_through(scene).any(|mesh| self.meshes[mesh].repeated.is_some())
            || !self.has_characters_of(scene)
        {
            return false;
        }
        let pairs = self.sources.iter().zip(&scene.meshes).enumerate();
        let changed = pairs.filter(|(_, (known, new))| !Arc::ptr_eq(known, new));
        let changed: Vec<_> = changed.map(|(number, _)| number).collect();
        let fits = |&number: &usize| {
            let (known, new, range) = (
                &self.sources[number],
                &scene.meshes[number],
                &self.meshes[number],
            );
            range.finest == 0
                && !range.is_posed
                && range.repeated.is_none()
                && known.has_triangles_of(new)
        };
        if !changed.iter().all(fits) {
            return false;
        }
        for number in changed {
            let (mesh, range) = (&scene.meshes[number], &mut self.meshes[number]);
            let first = u64::from(range.vertices.start) * size_of::<crate::mesh::Vertex>() as u64;
            queue.write_buffer(&self.vertices, first, bytemuck::cast_slice(&mesh.vertices));
            (range.center, range.radius) = mesh.bounds();
            self.sources[number] = mesh.clone();
        }
        true
    }

    /// True if the same meshes bend, and as far as before.
    fn has_characters_of(&self, scene: &Scene) -> bool {
        let posed = self.meshes.iter().filter(|mesh| mesh.is_posed).count();
        let same = |mesh: usize, reach| {
            let known = &self.meshes[mesh];
            known.is_posed && (known.center, known.radius) == reach
        };
        let mut all = scene.characters.iter().flat_map(|one| {
            let meshes = one.meshes.iter();
            meshes.map(|&mesh| same(mesh, one.reach))
        });
        posed
            == scene
                .characters
                .iter()
                .map(|one| one.meshes.len())
                .sum::<usize>()
            && all.all(|same| same)
    }

    fn has_images_of(&self, scene: &Scene) -> bool {
        self.image_sources.len() == scene.images.len()
            && (self.image_sources.iter().zip(&scene.images)).all(|(a, b)| Arc::ptr_eq(a, b))
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let images = &self.image_sources;
        [self.colors, self.values] = upload_images(device, queue, images, self.largest_image);
    }

    /// Gets the images ready: `whole` ones, and what can be seen of them as tiles. Returns true if
    /// they have to be bound again.
    pub fn load_images(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        whole: bool,
        tiles: bool,
    ) -> bool {
        let mut changed = false;
        if tiles != self.virtual_textures.is_some() {
            self.virtual_textures =
                tiles.then(|| VirtualTextures::new(device, queue, &self.image_sources, None));
            changed = true;
        }
        self.largest_image = if whole {
            LARGEST_WHOLE
        } else {
            virtual_textures::TILE
        };
        let size = image_size(device, &self.image_sources, self.largest_image);
        if size != self.colors.texture().width() {
            self.upload(device, queue);
            changed = true;
        }
        changed
    }

    pub fn has_tiles(&self) -> bool {
        self.virtual_textures.is_some()
    }

    /// What shaders need to read images, at these places. The rest is at the same one everywhere.
    pub fn image_bindings(
        &self,
        [colors, values, sampler]: [u32; 3],
    ) -> impl Iterator<Item = (u32, wgpu::BindingResource<'_>)> {
        let tiles = self.virtual_textures.iter();
        [
            (colors, gfx::view(&self.colors)),
            (values, gfx::view(&self.values)),
            (sampler, wgpu::BindingResource::Sampler(&self.image_sampler)),
        ]
        .into_iter()
        .chain(tiles.flat_map(VirtualTextures::bindings))
    }

    /// Changes to an edited version of the scene. Meshes that didn't change stay where they are.
    pub fn edit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        time: f32,
        air: &Breeze,
    ) -> Edit {
        if self.tracks.is_made() != scene.graphs.soft {
            self.tracks = Map::new(device, scene.graphs.soft);
        }
        self.moving = scene.moving();
        self.lights_move = scene.lights.iter().any(Light::changes);
        let same_objects = self.object_copy.len() == scene.objects.len()
            && (self.object_copy.iter().zip(&scene.objects))
                .all(|(known, object)| known.mesh as usize == object.mesh);
        let same_meshes = self.has_meshes_of(scene)
            && self.keeping[0] == self.keeping[1]
            && see_through(scene).all(|mesh| self.meshes[mesh].repeated.is_none());
        let same_buffers = same_meshes || self.write_shaped(queue, scene);
        if !same_buffers {
            self.keeping[1] = self.keeping[0];
            let repeats = match self.keeping[0] {
                Keeping::Once => self.repeats.find(scene),
                _ => {
                    self.repeats.forget_others(scene);
                    Vec::new()
                }
            };
            let new = Geometry::new(device, queue, scene, self.keeping[0], &repeats);
            self.streaming = new.streaming;
            self.vertices = new.vertices;
            self.uvs = new.uvs;
            self.indices = new.indices;
            self.meshes = new.meshes;
            self.sources = scene.meshes.clone();
        }
        if !same_buffers
            || self
                .skinning
                .as_ref()
                .is_some_and(|known| !known.fits(scene))
        {
            let last = self.skinning.take();
            self.skinning = Skinning::new(device, scene, &self.vertices, &self.meshes, last);
        }
        if let Some(skinning) = &mut self.skinning {
            skinning.forget();
            skinning.update(queue, scene, &mut self.meshes, time, time, air);
        }
        if let Some(streaming) = &mut self.streaming {
            streaming.objects_changed();
        }
        let batches = batches(scene, &self.meshes);
        let new_images = !self.has_images_of(scene);
        if new_images {
            self.image_sources = scene.images.clone();
            self.upload(device, queue);
            if let Some(last) = &self.virtual_textures {
                let new = VirtualTextures::new(device, queue, &scene.images, Some(last));
                self.virtual_textures = Some(new);
            }
        }
        if !same_meshes
            || new_images
            || !same_objects
            || self.batches != batches
            || self.parameter_count != scene.graphs.parameters.len()
            || self.light_count as usize != scene.lights.len()
            || self.decal_count as usize != scene.decals.len()
            || self.water_count as usize != scene.waters.len()
            || self.object_count as usize != scene.solid_count()
            || self.material_count != scene.materials.len()
        {
            let new = Changing::new(device, scene, &self.meshes, &batches, time);
            self.objects = new.objects;
            self.stand_ins = new.stand_ins;
            let none = vec![StandIn::zeroed(); new.object_copy.len()];
            self.stand_in_copy = RefCell::new(none);
            self.materials = new.materials;
            self.parameters = new.parameters;
            self.lights = new.lights;
            self.decals = new.decals;
            self.decal_count = scene.decals.len() as u32;
            self.waters = new.waters;
            self.water_count = scene.waters.len() as u32;
            self.object_copy = new.object_copy;
            self.batches = batches;
            self.object_count = scene.solid_count() as u32;
            self.light_count = scene.lights.len() as u32;
            self.material_count = scene.materials.len();
            self.parameter_count = scene.graphs.parameters.len();
            return match same_meshes {
                true => Edit::Replaced,
                false => Edit::ReplacedMeshes,
            };
        }
        for (index, data) in self.object_copy.iter_mut().enumerate() {
            *data = object_data(scene, &self.meshes, &self.batches, index, time, time);
        }
        write(queue, &self.objects, &self.object_copy);
        write(queue, &self.materials, &material_data(scene, time));
        write(queue, &self.parameters, &scene.graphs.parameters);
        write(queue, &self.lights, &light_data(scene, time));
        write(queue, &self.decals, &decal_data(scene, time));
        write(queue, &self.waters, &water_data(scene, time, time));
        Edit::Kept
    }

    /// True if nothing in the scene looks different at these times.
    pub fn is_same_at(&self, scene: &Scene, a: f32, b: f32) -> bool {
        scene.is_same_with(&self.moving, a, b)
    }

    /// True if some objects are somewhere else at another time.
    pub fn has_moving(&self) -> bool {
        !self.moving.is_empty()
    }

    /// Says which impostor can be drawn instead of each object.
    pub fn set_impostors(&self, queue: &wgpu::Queue, impostors: &[u32]) {
        let mut all = self.stand_in_copy.borrow_mut();
        for (stand_in, impostor) in all.iter_mut().zip(impostors) {
            stand_in.impostor = *impostor;
        }
        queue.write_buffer(&self.stand_ins, 0, bytemuck::cast_slice(&all));
    }

    /// Says which voxels can be drawn instead of each object, with everything but the impostor.
    pub fn set_voxels(&self, queue: &wgpu::Queue, voxels: &[StandIn]) {
        let mut all = self.stand_in_copy.borrow_mut();
        for (stand_in, voxels) in all.iter_mut().zip(voxels) {
            *stand_in = StandIn {
                impostor: stand_in.impostor,
                ..*voxels
            };
        }
        queue.write_buffer(&self.stand_ins, 0, bytemuck::cast_slice(&all));
    }

    pub fn keeping(&self) -> Keeping {
        self.keeping[1]
    }

    /// From the next `edit` on, meshes are kept like this.
    pub fn set_keeping(&mut self, keeping: Keeping) {
        self.keeping[0] = keeping;
    }

    /// Brings meshes that the camera comes close to, and returns the ones that changed. With `all`,
    /// it doesn't leave any of them for the next frames.
    pub fn stream(
        &mut self,
        queue: &wgpu::Queue,
        scene: &Scene,
        view: streaming::View,
        all: bool,
    ) -> Vec<usize> {
        let Some(streaming) = &mut self.streaming else {
            return Vec::new();
        };
        let buffers = [&self.vertices, &self.uvs, &self.indices];
        streaming.update(queue, buffers, scene, &mut self.meshes, view, all)
    }

    /// How many bytes of the graphics card's memory the meshes take.
    #[cfg(test)]
    pub fn mesh_memory(&self) -> u64 {
        self.vertices.size() + self.uvs.size() + self.indices.size()
    }

    /// Moves everything that moves to where it is at `time`.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        scene: &Scene,
        [time, previous_time]: [f32; 2],
        air: &Breeze,
    ) {
        if let Some(skinning) = &mut self.skinning {
            skinning.update(queue, scene, &mut self.meshes, time, previous_time, air);
        }
        for &index in &self.moving {
            self.object_copy[index] = object_data(
                scene,
                &self.meshes,
                &self.batches,
                index,
                time,
                previous_time,
            );
        }
        // One large write is much faster than many small ones, even with unchanged objects
        // in between.
        if let (Some(&first), Some(&last)) = (self.moving.first(), self.moving.last()) {
            let offset = (first * size_of::<ObjectData>()) as u64;
            let changed = bytemuck::cast_slice(&self.object_copy[first..=last]);
            queue.write_buffer(&self.objects, offset, changed);
        }
        if !scene.changing_materials.is_empty() {
            write(queue, &self.materials, &material_data(scene, time));
        }
        if scene.decals.iter().any(|decal| decal.motion.is_some()) {
            write(queue, &self.decals, &decal_data(scene, time));
        }
        if scene.waters.iter().any(|water| water.motion.is_some()) {
            write(queue, &self.waters, &water_data(scene, time, previous_time));
        }
        if self.lights_move {
            write(queue, &self.lights, &light_data(scene, time));
        }
    }
}

/// The most memory that images may take on the graphics card, in bytes.
const IMAGE_MEMORY: usize = 1 << 30;
/// The most pixels on each side of an image that is not cut into tiles.
const LARGEST_WHOLE: u32 = 2048;

/// The size that all images get: that of the largest one, or less if there are too many.
fn image_size(device: &wgpu::Device, images: &[Arc<Image>], largest: u32) -> u32 {
    let images = shown(device, images);
    let pixel_bytes = if is_compressed(device) { 1 } else { 4 };
    let mut size = images.iter().map(|image| image.size()).max().unwrap_or(1);
    // Compressed images have at least one block.
    size = size.clamp(4, largest);
    // The smaller versions take a third more.
    while size > 4 && images.len() * (size as usize).pow(2) * pixel_bytes * 4 / 3 > IMAGE_MEMORY {
        size /= 2;
    }
    size
}

/// The images that there is a layer for.
fn shown<'a>(device: &wgpu::Device, images: &'a [Arc<Image>]) -> &'a [Arc<Image>] {
    let most = device.limits().max_texture_array_layers as usize;
    &images[..images.len().min(most)]
}

/// Puts all images in one array, because a shader can only choose freely within one. Returns it
/// twice: for images that are colors, and for those that hold plain numbers.
fn upload_images(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    images: &[Arc<Image>],
    largest: u32,
) -> [wgpu::TextureView; 2] {
    let size = image_size(device, images, largest);
    let count = images.len();
    let images = shown(device, images);
    if images.len() < count {
        log::warn!("only {} of {count} images are shown", images.len());
    }
    let compressed = is_compressed(device);
    let (color_format, value_format) = if compressed {
        (Format::Bc7RgbaUnormSrgb, Format::Bc7RgbaUnorm)
    } else {
        (Format::Rgba8UnormSrgb, Format::Rgba8Unorm)
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("images"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: images.len().max(1) as u32,
        },
        mip_level_count: size.ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: value_format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[color_format],
        texture_binding_view_dimension: None,
    });
    for (layer, image) in images.iter().enumerate() {
        for (level, blocks) in image.levels_for(size).into_iter().enumerate() {
            let mut side = size >> level;
            let data = if compressed {
                // Only whole blocks can be written.
                side = side.max(4);
                blocks
            } else {
                decompress(&blocks, side as usize).into()
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level as u32,
                    origin: wgpu::Origin3d {
                        z: layer as u32,
                        ..Default::default()
                    },
                    ..texture.as_image_copy()
                },
                &data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    // The same for a row of pixels and one of blocks.
                    bytes_per_row: Some(side * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
        // Hands the image over, so that the copies on the way don't pile up.
        queue.submit([]);
    }
    [color_format, value_format].map(|format| {
        texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::scene::Motion;

    #[test]
    fn keys_are_asked_once_for_each_time() {
        let asked = Arc::new(AtomicU32::new(0));
        let count = asked.clone();
        let place = move |time: f32| {
            count.fetch_add(1, Ordering::Relaxed);
            Mat4::from_translation(Vec3::X * time)
        };
        let object = Object {
            mesh: 0,
            material: 0,
            transform: Mat4::IDENTITY,
            motion: Some(Motion::Keys(Arc::new(place))),
            sway: 0.0,
            clear: 0.0,
            random: 0.0,
        };
        let places = |time: f32, previous_time: f32| {
            let places = models(&object, time, previous_time).map(|rows| rows[0].w);
            (places, asked.swap(0, Ordering::Relaxed))
        };
        assert_eq!(places(2.0, 1.0), ([2.0, 1.0], 2));
        assert_eq!(places(2.0, 2.0), ([2.0, 2.0], 1));
    }
}
