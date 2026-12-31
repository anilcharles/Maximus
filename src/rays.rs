//! What rays can hit, for shaders that follow light through the scene.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slower but gives the same result.

use std::sync::Arc;

use glam::{Mat4, Vec3};

use crate::{
    gfx,
    mesh::{Mesh, Vertex},
    scene::Scene,
    scene_data::{self, Edit, MeshRange, SceneData},
};

/// What rays can hit. Must match the masks in rays.wgsl.
const GLOWING: u8 = 2;
const NOT_GLOWING: u8 = 1;

pub struct World {
    blases: Vec<Prepared>,
    pub tlas: wgpu::Tlas,
    /// Where each mesh starts, and whether it is seen from both sides.
    pub meshes: wgpu::Buffer,
    /// The moment that `follow` last placed the objects for. `None` if the scene was edited.
    placed: Option<f32>,
    /// Where the camera was when all objects were placed.
    around: Vec3,
    detail: Detail,
}

/// How exactly rays see the scene.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    /// For light that bounces, which is only known for points that are half a meter apart. Rays see
    /// simpler versions of meshes and nothing small, such as grass, which is much faster and takes
    /// much less memory in a forest.
    Rough,
    Everything,
}

/// How far a rough mesh may be from the real one, as a part of its size.
const ROUGH: f32 = 0.02;
/// Objects with a smaller radius than this, in meters, are left out of a rough world.
const SMALL: f32 = 0.35;
/// Further than this from the camera, in meters, a rough world only has what is `LARGE`. The points
/// that know the light are much closer.
const FAR: f32 = 300.0;
/// The radius of what is never left out, such as the parts of a terrain, in meters.
const LARGE: f32 = 20.0;
/// How far the camera goes before a rough world is made around it again.
const MOVES_ON: f32 = 60.0;

impl Detail {
    /// Which version of a mesh rays see.
    fn lod(self, mesh: &MeshRange) -> usize {
        let fits = |(_, error): &(_, f32)| *error <= mesh.radius * ROUGH;
        match self {
            Self::Everything => 0,
            Self::Rough => mesh.lods.iter().rposition(fits).unwrap_or(0),
        }
    }

    /// `around` is where the camera is.
    fn shows(self, mesh: &MeshRange, transform: Mat4, around: Vec3) -> bool {
        if self == Self::Everything {
            return true;
        }
        let axes = [transform.x_axis, transform.y_axis, transform.z_axis];
        let radius = mesh.radius
            * axes
                .map(|axis| axis.length())
                .into_iter()
                .fold(0.0, f32::max);
        let near = || transform.transform_point3(mesh.center).distance(around) < FAR + radius;
        radius >= LARGE || radius >= SMALL && near()
    }
}

impl World {
    pub fn is_possible(device: &wgpu::Device) -> bool {
        let needed = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        device.features().contains(needed)
    }

    /// Only call this if it is possible. The objects still have to be placed.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        data: &SceneData,
        detail: Detail,
    ) -> Self {
        Self {
            blases: create_blases(device, queue, scene, data, &[], detail),
            tlas: create_tlas(device, scene),
            meshes: create_meshes(device, scene, data, detail),
            placed: None,
            around: Vec3::ZERO,
            detail,
        }
    }

    pub fn detail(&self) -> Detail {
        self.detail
    }

    /// Follows an edit of the scene. Unless everything was kept, whatever was bound to this
    /// has to be bound again, and all objects placed again.
    pub fn edit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        data: &SceneData,
        edit: Edit,
    ) {
        self.placed = None;
        if edit == Edit::ReplacedMeshes {
            let known = std::mem::take(&mut self.blases);
            self.blases = create_blases(device, queue, scene, data, &known, self.detail);
            self.meshes = create_meshes(device, scene, data, self.detail);
        }
        if edit != Edit::Kept {
            self.tlas = create_tlas(device, scene);
        }
    }

    /// Call when meshes are somewhere else in the same buffers, and look different.
    pub fn meshes_moved(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        data: &SceneData,
        moved: &[usize],
    ) {
        let mut encoder = device.create_command_encoder(&Default::default());
        for &mesh in moved {
            self.blases[mesh].blas = create_blas(device, &mut encoder, data, mesh, self.detail);
            self.blases[mesh].is_whole = data.meshes[mesh].is_whole;
        }
        let meshes = mesh_places(scene, data, self.detail);
        queue.write_buffer(&self.meshes, 0, bytemuck::cast_slice(&meshes));
        queue.submit([encoder.finish()]);
        self.placed = None;
    }

    /// Lets rays hit the objects where they are at `time`, if they aren't there already.
    pub fn follow(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        data: &SceneData,
        camera: Vec3,
        time: f32,
    ) {
        if self.detail == Detail::Rough && self.around.distance(camera) > MOVES_ON {
            self.placed = None;
        }
        if self.placed.is_none() {
            self.around = camera;
        }
        let moves = || {
            !scene.changing_materials.is_empty()
                || scene.objects.iter().any(|object| object.motion.is_some())
        };
        if self.placed.is_none_or(|placed| placed != time && moves()) {
            let only_moving = self.placed.is_some();
            self.place(encoder, scene, data, time, only_moving);
        }
        self.placed = Some(time);
    }

    /// Puts every object where it is at `time`. With `only_moving`, the others are still right.
    pub fn place(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        data: &SceneData,
        time: f32,
        only_moving: bool,
    ) {
        let materials = scene.materials_at(time);
        for (index, object) in scene.objects.iter().enumerate() {
            // A material that starts to glow changes the object, too.
            if only_moving && object.motion.is_none() && scene.changing_materials.is_empty() {
                continue;
            }
            let material = &materials[object.material];
            let glows = material.emission > 0.0;
            // The mesh was prepared for its own material, but the object can have another.
            // Rays that ask each leaf for its holes take most of the time in a forest.
            let flags = match (
                self.detail,
                self.blases[object.mesh].source.cutout,
                material.is_cut_out(),
            ) {
                (Detail::Rough, _, _) | (_, true, false) => {
                    wgpu::AccelerationStructureInstanceFlags::FORCE_OPAQUE
                }
                (_, false, true) => wgpu::AccelerationStructureInstanceFlags::FORCE_NO_OPAQUE,
                _ => wgpu::AccelerationStructureInstanceFlags::empty(),
            };
            let transform = object.transform_at(time);
            if !self
                .detail
                .shows(&data.meshes[object.mesh], transform, self.around)
            {
                self.tlas[index] = None;
                continue;
            }
            let transform = scene_data::rows(transform);
            self.tlas[index] = Some(wgpu::TlasInstance::new(
                &self.blases[object.mesh].blas,
                bytemuck::cast(transform),
                index as u32,
                if glows { GLOWING } else { NOT_GLOWING },
                0,
                flags,
            ));
        }
        encoder.build_acceleration_structures([], [&self.tlas]);
    }
}

/// A mesh that rays can hit.
#[derive(Clone)]
struct Prepared {
    source: Arc<Mesh>,
    blas: wgpu::Blas,
    /// Or only its simplest version.
    is_whole: bool,
}

/// Room for all objects of a scene.
fn create_tlas(device: &wgpu::Device, scene: &Scene) -> wgpu::Tlas {
    device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("world"),
        max_instances: scene.objects.len().max(1) as u32,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    })
}

fn create_meshes(
    device: &wgpu::Device,
    scene: &Scene,
    data: &SceneData,
    detail: Detail,
) -> wgpu::Buffer {
    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
    gfx::buffer(device, "meshes", &mesh_places(scene, data, detail), usage)
}

fn mesh_places(scene: &Scene, data: &SceneData, detail: Detail) -> Vec<[u32; 4]> {
    (data.meshes.iter())
        .zip(&scene.meshes)
        .map(|(range, mesh)| {
            let two_sided = u32::from(mesh.two_sided);
            let indices = &range.lods[detail.lod(range)].0;
            [indices.start, range.vertices.start, two_sided, 0]
        })
        .collect()
}

/// Prepares every mesh for tracing rays, except for those that are `known` already.
fn create_blases(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &Scene,
    data: &SceneData,
    known: &[Prepared],
    detail: Detail,
) -> Vec<Prepared> {
    let mut encoder = device.create_command_encoder(&Default::default());
    let blases = (scene.meshes.iter().enumerate())
        .map(|(number, source)| {
            let is_whole = data.meshes[number].is_whole;
            // The simplest version of a mesh has triangles of its own.
            let known = known
                .iter()
                .find(|known| known.is_whole == is_whole && Arc::ptr_eq(&known.source, source));
            known.cloned().unwrap_or_else(|| Prepared {
                source: source.clone(),
                blas: create_blas(device, &mut encoder, data, number, detail),
                is_whole,
            })
        })
        .collect();
    queue.submit([encoder.finish()]);
    // Without this wait, the first picture of a large scene came out empty on Metal. A lost
    // device is noticed when the next frame is drawn.
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    blases
}

fn create_blas(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    data: &SceneData,
    mesh: usize,
    detail: Detail,
) -> wgpu::Blas {
    let mesh = &data.meshes[mesh];
    let indices = &mesh.lods[detail.lod(mesh)].0;
    let size = wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: mesh.vertices.len() as u32,
        index_format: Some(wgpu::IndexFormat::Uint32),
        index_count: Some(indices.len() as u32),
        // Rays only have to look at the images of what has holes.
        flags: if mesh.cutout {
            wgpu::AccelerationStructureGeometryFlags::empty()
        } else {
            wgpu::AccelerationStructureGeometryFlags::OPAQUE
        },
    };
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("mesh"),
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    );
    encoder.build_acceleration_structures(
        [&wgpu::BlasBuildEntry {
            blas: &blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size: &size,
                vertex_buffer: &data.vertices,
                first_vertex: mesh.vertices.start,
                vertex_stride: size_of::<Vertex>() as u64,
                index_buffer: Some(&data.indices),
                first_index: Some(indices.start),
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        }],
        [],
    );
    blas
}
