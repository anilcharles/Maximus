//! What rays can hit, for shaders that follow light through the scene.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slower but gives the same result.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};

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
/// What is see-through.
const GLASS: u8 = 4;
/// The most triangles that stay prepared for scenes that aren't shown.
const MOST_RESTING: usize = 8_000_000;

pub struct World {
    device: wgpu::Device,
    queue: wgpu::Queue,
    blases: Vec<Prepared>,
    /// From scenes before this one, the latest last. Preparing a large model takes a while.
    resting: Vec<Resting>,
    pub tlas: wgpu::Tlas,
    keeper: Keeper,
    /// Where each mesh starts, and whether it is seen from both sides.
    pub meshes: wgpu::Buffer,
    /// The moment that `follow` last placed the objects for. `None` if the scene was edited.
    placed: Option<f32>,
    /// The meshes that changed since then, while everything else stayed. Empty if none did.
    changed: Vec<bool>,
    /// Where the camera was when all objects were placed.
    around: Vec3,
    /// One of `FAR`.
    far: f32,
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
/// that know the light are at most 65 m away. Without `Savings::rays`, it is the second.
const FAR: [f32; 2] = [160.0, 300.0];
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
    fn shows(self, mesh: &MeshRange, transform: Mat4, (around, far): (Vec3, f32)) -> bool {
        if self == Self::Everything {
            return true;
        }
        let axes = [transform.x_axis, transform.y_axis, transform.z_axis];
        let radius = mesh.radius
            * axes
                .map(|axis| axis.length())
                .into_iter()
                .fold(0.0, f32::max);
        let near = || transform.transform_point3(mesh.center).distance(around) < far + radius;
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
        let tlas = create_tlas(device, scene);
        Self {
            device: device.clone(),
            queue: queue.clone(),
            keeper: Keeper::new(device, &tlas),
            blases: create_blases(device, queue, scene, data, (&[], &[]), detail),
            resting: Vec::new(),
            tlas,
            meshes: create_meshes(device, scene, data, detail),
            placed: None,
            changed: Vec::new(),
            around: Vec3::ZERO,
            far: FAR[0],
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
        // Nobody needs a mesh again that isn't in memory any more.
        self.resting
            .retain(|resting| resting.source.strong_count() > 0);
        if edit == Edit::ReplacedMeshes {
            let known = std::mem::take(&mut self.blases);
            let old = (&known[..], &self.resting[..]);
            self.blases = create_blases(device, queue, scene, data, old, self.detail);
            self.rest(known);
            self.meshes = create_meshes(device, scene, data, self.detail);
        }
        if edit != Edit::Kept {
            self.tlas = create_tlas(device, scene);
            self.keeper = Keeper::new(device, &self.tlas);
        }
    }

    /// Keeps what was prepared and isn't in the scene now.
    fn rest(&mut self, known: Vec<Prepared>) {
        // One that bends looks like no other.
        let stiff = self.blases.iter().filter(|shown| !shown.is_posed);
        let shown: HashSet<_> = stiff.map(|shown| shown.key().0).collect();
        self.resting
            .retain(|resting| !shown.contains(&resting.key().0));
        let gone = known
            .into_iter()
            .filter(|known| !known.is_posed && !shown.contains(&known.key().0));
        self.resting.extend(gone.map(|gone| Resting {
            triangles: gone.source.indices.len() / 3,
            source: Arc::downgrade(&gone.source),
            blas: gone.blas,
            finest: gone.finest,
        }));
        let mut triangles: usize = self.resting.iter().map(|resting| resting.triangles).sum();
        self.resting.retain(|resting| {
            let stays = triangles <= MOST_RESTING;
            if !stays {
                triangles -= resting.triangles;
            }
            stays
        });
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
            self.blases[mesh].finest = data.meshes[mesh].finest;
        }
        let meshes = mesh_places(scene, data, self.detail);
        queue.write_buffer(&self.meshes, 0, bytemuck::cast_slice(&meshes));
        queue.submit([encoder.finish()]);
        // See `bend`.
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        self.changed.resize(self.blases.len(), false);
        for &mesh in moved {
            self.changed[mesh] = true;
        }
    }

    /// See `Savings::rays`.
    pub fn sees_less(&mut self, less: bool) {
        let far = FAR[usize::from(!less)];
        if self.far != far {
            self.far = far;
            self.placed = None;
        }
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
        let bends = self.bend(data);
        if self.detail == Detail::Rough && self.around.distance(camera) > MOVES_ON {
            self.placed = None;
        }
        if self.placed.is_none() {
            self.around = camera;
        }
        let moves = || !scene.changing_materials.is_empty() || data.has_moving();
        let changes = !self.changed.is_empty();
        if bends || changes || self.placed.is_none_or(|placed| placed != time && moves()) {
            let only_moving = self.placed.is_some();
            self.place(encoder, scene, data, time, only_moving);
        }
        self.placed = Some(time);
    }

    /// Prepares the meshes again that bones have moved since the last time. If that returns true, the
    /// objects have to be placed again too.
    pub fn bend(&mut self, data: &SceneData) -> bool {
        let pairs = self.blases.iter().zip(&data.meshes);
        if pairs
            .into_iter()
            .all(|(known, mesh)| known.pose == mesh.pose)
        {
            return false;
        }
        // On Metal, nothing else keeps rays and the placing of objects from using a mesh while it is
        // being prepared: wgpu only tells Metal where the meshes are. Rays then missed the characters,
        // or the graphics card hung. A lost device is noticed when the next frame is drawn.
        let wait = || {
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        };
        wait();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for (number, (prepared, mesh)) in self.blases.iter_mut().zip(&data.meshes).enumerate() {
            if prepared.pose != mesh.pose {
                prepared.pose = mesh.pose;
                build_blas(&mut encoder, data, number, &prepared.blas, self.detail);
            }
        }
        self.queue.submit([encoder.finish()]);
        wait();
        true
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
            let is_changed = self
                .changed
                .get(object.mesh)
                .is_some_and(|changed| *changed);
            if only_moving
                && !is_changed
                && object.motion.is_none()
                && scene.changing_materials.is_empty()
            {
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
            if !self.detail.shows(
                &data.meshes[object.mesh],
                transform,
                (self.around, self.far),
            ) {
                self.tlas[index] = None;
                continue;
            }
            let transform = scene_data::rows(transform);
            self.tlas[index] = Some(wgpu::TlasInstance::new(
                &self.blases[object.mesh].blas,
                bytemuck::cast(transform),
                index as u32,
                match (material.see_through, glows) {
                    (true, _) => GLASS,
                    (_, true) => GLOWING,
                    _ => NOT_GLOWING,
                },
                0,
                flags,
            ));
        }
        self.changed.clear();
        encoder.build_acceleration_structures([], [&self.tlas]);
        self.keeper.keep(encoder);
    }
}

/// Keeps the meshes in the memory of the graphics card while the objects are placed. On Metal, wgpu
/// only asks for that where rays are followed. Meshes that macOS had moved out were taken for empty,
/// and rays hit nothing.
struct Keeper {
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
}

/// Finds nothing. That it could is enough to keep all meshes in memory.
const KEEP: &str = "
enable wgpu_ray_query;

@group(0) @binding(0) var world: acceleration_structure;

@compute @workgroup_size(1)
fn main() {
    var query: ray_query;
    let nowhere = RayDesc(0u, 0u, 0.0, 0.0, vec3f(0.0), vec3f(0.0, 1.0, 0.0));
    rayQueryInitialize(&query, world, nowhere);
}
";

impl Keeper {
    fn new(device: &wgpu::Device, tlas: &wgpu::Tlas) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("keep meshes"),
            source: wgpu::ShaderSource::Wgsl(KEEP.into()),
        });
        let pipeline = gfx::compute_pipeline(device, "keep meshes", &shader, "main");
        let layout = pipeline.get_bind_group_layout(0);
        let bindings = gfx::bind(device, &layout, &[(0, tlas.as_binding())]);
        Self { pipeline, bindings }
    }

    /// Has to be in the same submission as what places the objects.
    fn keep(&self, encoder: &mut wgpu::CommandEncoder) {
        gfx::compute(
            encoder,
            &mut None,
            "keep meshes",
            &self.pipeline,
            &self.bindings,
            (1, 1),
        );
    }
}

/// A mesh that rays can hit.
#[derive(Clone)]
struct Prepared {
    source: Arc<Mesh>,
    blas: wgpu::Blas,
    /// See `MeshRange::finest`.
    finest: usize,
    /// What `MeshRange::pose` was. 0 if nothing bends it.
    pose: u64,
    is_posed: bool,
}

impl Prepared {
    fn key(&self) -> (*const Mesh, usize) {
        (Arc::as_ptr(&self.source), self.finest)
    }
}

/// A mesh that was prepared for a scene before this one. It is of use as long as someone has the mesh.
struct Resting {
    source: Weak<Mesh>,
    blas: wgpu::Blas,
    finest: usize,
    triangles: usize,
}

impl Resting {
    fn key(&self) -> (*const Mesh, usize) {
        (self.source.as_ptr(), self.finest)
    }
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

/// About how many triangles are prepared at once. macOS stops work that keeps the graphics card for
/// seconds. A large landscape then had nothing that rays could hit.
const AT_ONCE: usize = 1 << 20;

/// Prepares every mesh for tracing rays, except for those that are `known` or `resting` already.
fn create_blases(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &Scene,
    data: &SceneData,
    (known, resting): (&[Prepared], &[Resting]),
    detail: Detail,
) -> Vec<Prepared> {
    let known = known.iter().filter(|known| !known.is_posed);
    let known = known.map(|known| (known.key(), &known.blas));
    let resting = resting.iter().map(|resting| (resting.key(), &resting.blas));
    let known: HashMap<_, _> = known.chain(resting).collect();
    // The vertices have to be on the graphics card before anything is built from them.
    queue.submit([]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut triangles = 0;
    // Without this wait, the first picture of a large scene came out empty on Metal. A lost device is
    // noticed when the next frame is drawn.
    let build = |encoder: wgpu::CommandEncoder| {
        queue.submit([encoder.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    };
    let blases = (scene.meshes.iter().enumerate())
        .map(|(number, source)| {
            // What is there of a mesh has triangles of its own.
            let finest = data.meshes[number].finest;
            let mesh = &data.meshes[number];
            let blas = known.get(&(Arc::as_ptr(source), finest));
            let blas = blas.filter(|_| !mesh.is_posed);
            Prepared {
                source: source.clone(),
                blas: blas.map(|&blas| blas.clone()).unwrap_or_else(|| {
                    if triangles >= AT_ONCE {
                        let next = device.create_command_encoder(&Default::default());
                        build(std::mem::replace(&mut encoder, next));
                        triangles = 0;
                    }
                    let mesh = &data.meshes[number];
                    // At least one, to know that there is something to build.
                    triangles += (mesh.lods[detail.lod(mesh)].0.len() / 3).max(1);
                    create_blas(device, &mut encoder, data, number, detail)
                }),
                finest,
                pose: mesh.pose,
                is_posed: mesh.is_posed,
            }
        })
        .collect();
    if triangles > 0 {
        build(encoder);
    }
    blases
}

fn blas_size(
    data: &SceneData,
    mesh: usize,
    detail: Detail,
) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    let mesh = &data.meshes[mesh];
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: mesh.vertices.len() as u32,
        index_format: Some(wgpu::IndexFormat::Uint32),
        index_count: Some(mesh.lods[detail.lod(mesh)].0.len() as u32),
        // Rays only have to look at the images of what has holes.
        flags: if mesh.cutout {
            wgpu::AccelerationStructureGeometryFlags::empty()
        } else {
            wgpu::AccelerationStructureGeometryFlags::OPAQUE
        },
    }
}

fn create_blas(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    data: &SceneData,
    mesh: usize,
    detail: Detail,
) -> wgpu::Blas {
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("mesh"),
            // What bends is prepared again for every frame.
            flags: if data.meshes[mesh].is_posed {
                wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD
            } else {
                wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE
            },
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![blas_size(data, mesh, detail)],
        },
    );
    build_blas(encoder, data, mesh, &blas, detail);
    blas
}

fn build_blas(
    encoder: &mut wgpu::CommandEncoder,
    data: &SceneData,
    mesh: usize,
    blas: &wgpu::Blas,
    detail: Detail,
) {
    let size = blas_size(data, mesh, detail);
    let mesh = &data.meshes[mesh];
    encoder.build_acceleration_structures(
        [&wgpu::BlasBuildEntry {
            blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size: &size,
                vertex_buffer: &data.vertices,
                first_vertex: mesh.vertices.start,
                vertex_stride: size_of::<Vertex>() as u64,
                index_buffer: Some(&data.indices),
                first_index: Some(mesh.lods[detail.lod(mesh)].0.start),
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        }],
        [],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        document::{Document, Library},
    };
    use crate::{gpu::Gpu, mesh, model::tests::write_square};

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn meshes_stay_prepared_while_they_are_in_memory() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !World::is_possible(&gpu.device) {
            return;
        }
        let path = write_square("rays", [0, 1, 2, 0, 2, 3]);
        let mut library = Library::new();
        let mut square = Document::default();
        square.objects = library.import(&path).unwrap().0;
        let empty = Document::default();
        let show = |library: &mut Library, document: &Document| {
            library.load_all(document);
            library.scene(document, Moves::Game)
        };
        let first = show(&mut library, &square);
        let (last, count) = (first.meshes.len() - 1, first.meshes.len());
        let mut data = SceneData::new(&gpu.device, &gpu.queue, &first);
        let mut world = World::new(&gpu.device, &gpu.queue, &first, &data, Detail::Everything);
        let mut go = |world: &mut World, scene: Scene| {
            let edit = data.edit(&gpu.device, &gpu.queue, &scene, 0.0);
            assert!(edit == Edit::ReplacedMeshes);
            world.edit(&gpu.device, &gpu.queue, &scene, &data, edit);
        };
        drop(first);
        let prepared = world.blases[last].blas.clone();
        go(&mut world, show(&mut library, &empty));
        assert_eq!((world.blases.len(), world.resting.len()), (count - 1, 1));
        go(&mut world, show(&mut library, &square));
        assert!(world.blases[last].blas == prepared && world.resting.is_empty());

        go(&mut world, show(&mut library, &empty));
        library.forget_others();
        let mut other = show(&mut library, &empty);
        other.meshes.push(Arc::new(mesh::cube()));
        go(&mut world, other);
        assert!(world.resting.is_empty());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
