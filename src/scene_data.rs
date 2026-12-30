//! A scene's data on the graphics card.

use std::{ops::Range, sync::Arc};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{gfx, mesh::Mesh, scene::Scene};

/// Must match `Object` in common.wgsl. The transforms are stored as rows.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ObjectData {
    model: [Vec4; 3],
    previous_model: [Vec4; 3],
    material: u32,
    mesh: u32,
    padding: [u32; 2],
}

/// Must match `Material` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialData {
    color: [f32; 3],
    roughness: f32,
    metallic: f32,
    emission: f32,
    padding: [f32; 2],
}

/// Must match `Light` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightData {
    position: [f32; 3],
    range: f32,
    color: [f32; 3],
    padding: f32,
}

/// Where a mesh is in the shared buffers.
pub struct MeshRange {
    /// The full mesh first, then its simpler versions, with how far each is from the full one.
    pub lods: Vec<(Range<u32>, f32)>,
    pub vertices: Range<u32>,
    /// A ball around the mesh.
    pub center: Vec3,
    pub radius: f32,
}

/// Neighbouring objects with the same mesh, which are drawn together.
pub struct Batch {
    pub mesh: usize,
    pub objects: Range<u32>,
    pub two_sided: bool,
}

/// What `SceneData::edit` had to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    /// All buffers are still the same ones.
    Kept,
    /// Something was added or removed, or has another mesh. `objects`, `materials` and `lights`
    /// are new buffers, so whatever was bound to them has to be bound again.
    Replaced,
    /// A mesh was changed, added or removed. All buffers are new ones.
    ReplacedMeshes,
}

pub struct SceneData {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub objects: wgpu::Buffer,
    pub materials: wgpu::Buffer,
    pub lights: wgpu::Buffer,
    pub meshes: Vec<MeshRange>,
    pub batches: Vec<Batch>,
    pub object_count: u32,
    pub light_count: u32,
    material_count: usize,
    /// What `vertices` and `indices` were made from.
    sources: Vec<Arc<Mesh>>,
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

fn object_data(scene: &Scene, index: usize, time: f32, previous_time: f32) -> ObjectData {
    let object = &scene.objects[index];
    ObjectData {
        model: rows(object.transform_at(time)),
        previous_model: rows(object.transform_at(previous_time)),
        material: object.material as u32,
        mesh: object.mesh as u32,
        padding: [0; 2],
    }
}

fn light_data(scene: &Scene, time: f32) -> Vec<LightData> {
    scene
        .lights
        .iter()
        .map(|light| LightData {
            position: light.position_at(time).to_array(),
            range: light.range,
            color: light.color.to_array(),
            padding: 0.0,
        })
        .collect()
}

fn material_data(scene: &Scene) -> Vec<MaterialData> {
    scene
        .materials
        .iter()
        .map(|material| MaterialData {
            color: material.color.to_array(),
            roughness: material.roughness,
            metallic: material.metallic,
            emission: material.emission,
            padding: [0.0; 2],
        })
        .collect()
}

fn moving(scene: &Scene) -> Vec<usize> {
    (0..scene.objects.len())
        .filter(|&index| scene.objects[index].motion.is_some())
        .collect()
}

fn batches(scene: &Scene) -> Vec<Batch> {
    let mut batches = Vec::new();
    for group in scene.objects.chunk_by(|a, b| a.mesh == b.mesh) {
        let first = batches.last().map_or(0, |batch: &Batch| batch.objects.end);
        batches.push(Batch {
            mesh: group[0].mesh,
            objects: first..first + group.len() as u32,
            two_sided: scene.meshes[group[0].mesh].two_sided,
        });
    }
    batches
}

/// The buffers that depend on how much is in the scene.
struct Changing {
    objects: wgpu::Buffer,
    materials: wgpu::Buffer,
    lights: wgpu::Buffer,
    object_copy: Vec<ObjectData>,
}

impl Changing {
    fn new(device: &wgpu::Device, scene: &Scene, time: f32) -> Self {
        let usage = Usage::STORAGE | Usage::COPY_DST;
        let object_copy: Vec<_> = (0..scene.objects.len())
            .map(|index| object_data(scene, index, time, time))
            .collect();
        Self {
            objects: gfx::buffer(device, "objects", &object_copy, usage),
            materials: gfx::buffer(device, "materials", &material_data(scene), usage),
            lights: gfx::buffer(device, "lights", &light_data(scene, time), usage),
            object_copy,
        }
    }
}

/// The buffers with every mesh.
struct Geometry {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    meshes: Vec<MeshRange>,
}

impl Geometry {
    fn new(device: &wgpu::Device, scene: &Scene) -> Self {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut meshes = Vec::new();
        for mesh in &scene.meshes {
            let first_vertex = vertices.len() as u32;
            vertices.extend_from_slice(&mesh.vertices);
            let mut add = |new: &[u32], error| {
                let first = indices.len() as u32;
                indices.extend_from_slice(new);
                (first..indices.len() as u32, error)
            };
            let mut lods = vec![add(&mesh.indices, 0.0)];
            lods.extend(mesh.lods.iter().map(|lod| add(&lod.indices, lod.error)));
            let (center, radius) = mesh.bounds();
            meshes.push(MeshRange {
                center,
                radius,
                lods,
                vertices: first_vertex..vertices.len() as u32,
            });
        }

        let mut usage = Usage::STORAGE;
        if device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        {
            usage |= Usage::BLAS_INPUT;
        }
        Self {
            vertices: gfx::buffer(device, "vertices", &vertices, usage | Usage::VERTEX),
            indices: gfx::buffer(device, "indices", &indices, usage | Usage::INDEX),
            meshes,
        }
    }
}

impl SceneData {
    pub fn new(device: &wgpu::Device, scene: &Scene) -> Self {
        let Geometry {
            vertices,
            indices,
            meshes,
        } = Geometry::new(device, scene);
        let Changing {
            objects,
            materials,
            lights,
            object_copy,
        } = Changing::new(device, scene, 0.0);
        Self {
            vertices,
            indices,
            objects,
            materials,
            lights,
            meshes,
            batches: batches(scene),
            object_count: scene.objects.len() as u32,
            light_count: scene.lights.len() as u32,
            moving: moving(scene),
            material_count: scene.materials.len(),
            sources: scene.meshes.clone(),
            object_copy,
            lights_move: scene.lights.iter().any(|light| light.motion.is_some()),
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
    }

    /// Changes to an edited version of the scene. Meshes that didn't change stay where they are.
    pub fn edit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        time: f32,
    ) -> Edit {
        self.moving = moving(scene);
        self.lights_move = scene.lights.iter().any(|light| light.motion.is_some());
        let same_objects = self.object_copy.len() == scene.objects.len()
            && (self.object_copy.iter().zip(&scene.objects))
                .all(|(known, object)| known.mesh as usize == object.mesh);
        let same_meshes = self.has_meshes_of(scene);
        if !same_meshes {
            let new = Geometry::new(device, scene);
            self.vertices = new.vertices;
            self.indices = new.indices;
            self.meshes = new.meshes;
            self.sources = scene.meshes.clone();
        }
        if !same_meshes
            || !same_objects
            || self.light_count as usize != scene.lights.len()
            || self.material_count != scene.materials.len()
        {
            let new = Changing::new(device, scene, time);
            self.objects = new.objects;
            self.materials = new.materials;
            self.lights = new.lights;
            self.object_copy = new.object_copy;
            self.batches = batches(scene);
            self.object_count = scene.objects.len() as u32;
            self.light_count = scene.lights.len() as u32;
            self.material_count = scene.materials.len();
            return match same_meshes {
                true => Edit::Replaced,
                false => Edit::ReplacedMeshes,
            };
        }
        for (index, data) in self.object_copy.iter_mut().enumerate() {
            *data = object_data(scene, index, time, time);
        }
        queue.write_buffer(&self.objects, 0, bytemuck::cast_slice(&self.object_copy));
        let materials = material_data(scene);
        queue.write_buffer(&self.materials, 0, bytemuck::cast_slice(&materials));
        let lights = light_data(scene, time);
        queue.write_buffer(&self.lights, 0, bytemuck::cast_slice(&lights));
        Edit::Kept
    }

    /// Moves everything that moves to where it is at `time`.
    pub fn update(&mut self, queue: &wgpu::Queue, scene: &Scene, time: f32, previous_time: f32) {
        for &index in &self.moving {
            self.object_copy[index] = object_data(scene, index, time, previous_time);
        }
        // One large write is much faster than many small ones, even with unchanged objects
        // in between.
        if let (Some(&first), Some(&last)) = (self.moving.first(), self.moving.last()) {
            let offset = (first * size_of::<ObjectData>()) as u64;
            let changed = bytemuck::cast_slice(&self.object_copy[first..=last]);
            queue.write_buffer(&self.objects, offset, changed);
        }
        if self.lights_move {
            let lights = light_data(scene, time);
            queue.write_buffer(&self.lights, 0, bytemuck::cast_slice(&lights));
        }
    }
}
