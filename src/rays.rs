//! What rays can hit, for shaders that follow light through the scene.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slower but gives the same result.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};

use glam::Vec3;

use crate::{
    gfx,
    mesh::{Mesh, Vertex},
    scene::Scene,
    scene_data::{self, Edit, SceneData},
};

/// What rays can hit. Must match the masks in rays.wgsl.
const GLOWING: u8 = 2;
const NOT_GLOWING: u8 = 1;
/// What is see-through.
const GLASS: u8 = 4;
/// The most triangles that stay prepared for scenes that aren't shown.
const MOST_RESTING: usize = 8_000_000;
/// How many triangles of characters are prepared again in one frame for those that take turns. Each of
/// their meshes counts as some more, because even a tiny one takes a while.
const TURN_TRIANGLES: usize = 200_000;
const MESH_COST: usize = 2_000;
/// How near characters are that always have a turn, in meters. Otherwise one could see that the shadows
/// on them lag behind.
const ALWAYS_WITHIN: f32 = 6.0;

pub struct World {
    device: wgpu::Device,
    queue: wgpu::Queue,
    blases: Vec<Prepared>,
    /// From scenes before this one, the latest last. Preparing a large model takes a while.
    resting: Vec<Resting>,
    pub tlas: wgpu::Tlas,
    /// Where each mesh starts, and whether it is seen from both sides.
    pub meshes: wgpu::Buffer,
    /// The moment that `follow` last placed the objects for. `None` if the scene was edited.
    placed: Option<f32>,
}

/// On Metal, nothing else keeps rays and the placing of objects from using a mesh while it is being
/// prepared: wgpu only tells Metal where the meshes are, and its barrier does nothing there. Rays then
/// missed characters that bend, or the graphics card hung. Elsewhere the barrier works.
fn wait_for_meshes(device: &wgpu::Device) {
    if cfg!(target_vendor = "apple") {
        // A lost device is noticed when the next frame is drawn.
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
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
    ) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            blases: create_blases(device, queue, scene, data, &[], &[]),
            resting: Vec::new(),
            tlas: create_tlas(device, scene),
            meshes: create_meshes(device, scene, data),
            placed: None,
        }
    }

    /// For shaders that say `//#use rays`. Must match rays.wgsl.
    pub fn bindings<'a>(&'a self, data: &'a SceneData) -> [(u32, wgpu::BindingResource<'a>); 12] {
        [
            (1, self.tlas.as_binding()),
            (2, data.objects.as_entire_binding()),
            (3, data.materials.as_entire_binding()),
            (4, self.meshes.as_entire_binding()),
            (5, data.vertices.as_entire_binding()),
            (6, data.indices.as_entire_binding()),
            (7, data.lights.as_entire_binding()),
            (23, data.uvs.as_entire_binding()),
            (24, gfx::view(&data.colors)),
            (25, gfx::view(&data.values)),
            (26, wgpu::BindingResource::Sampler(&data.image_sampler)),
            (27, data.parameters.as_entire_binding()),
        ]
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
            self.blases = create_blases(device, queue, scene, data, &known, &self.resting);
            self.rest(known);
            self.meshes = create_meshes(device, scene, data);
        }
        if edit != Edit::Kept {
            self.tlas = create_tlas(device, scene);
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
            detail: gone.detail,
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
            self.blases[mesh].blas = create_blas(device, &mut encoder, data, mesh);
            self.blases[mesh].detail = data.meshes[mesh].lods[0].0.len();
        }
        let meshes = mesh_places(scene, data);
        queue.write_buffer(&self.meshes, 0, bytemuck::cast_slice(&meshes));
        queue.submit([encoder.finish()]);
        wait_for_meshes(device);
        self.placed = None;
    }

    /// Lets rays hit the objects where they are at `time`, if they aren't there already. Seen from
    /// `turns_from`, if there is one, characters take turns with how they bend, so that a crowd
    /// doesn't slow down every frame. The near ones have theirs more often.
    pub fn follow(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        data: &SceneData,
        time: f32,
        turns_from: Option<Vec3>,
    ) {
        let bends = match turns_from {
            Some(eye) => {
                let chosen = self.next_turns(scene, data, time, eye);
                self.bend_some(data, &chosen)
            }
            None => self.bend(data),
        };
        let moves = || {
            !scene.changing_materials.is_empty()
                || scene.objects.iter().any(|object| object.motion.is_some())
        };
        if bends || self.placed.is_none_or(|placed| placed != time && moves()) {
            let only_moving = self.placed.is_some();
            self.place(encoder, scene, time, only_moving);
        }
        self.placed = Some(time);
    }

    /// The meshes of those characters that are prepared again in this frame: the longer they waited and
    /// the nearer they are, the sooner.
    fn next_turns(&self, scene: &Scene, data: &SceneData, time: f32, eye: Vec3) -> Vec<usize> {
        let waited = |mesh: usize| data.meshes[mesh].pose.abs_diff(self.blases[mesh].pose);
        let mut places = HashMap::new();
        for object in &scene.objects {
            if data.meshes[object.mesh].is_posed {
                let place = || object.transform_at(time).w_axis.truncate();
                places.entry(object.mesh).or_insert_with(place);
            }
        }
        let waiting = scene.characters.iter().filter_map(|one| {
            let longest = one.meshes.iter().map(|&mesh| waited(mesh)).max()?;
            let place = one.meshes.iter().find_map(|mesh| places.get(mesh));
            let distance = place.map_or(f32::MAX, |place| place.distance(eye));
            let need = match distance < ALWAYS_WITHIN {
                true => f32::INFINITY,
                false => longest as f32 / distance,
            };
            (longest > 0).then_some((need, &one.meshes))
        });
        let cost = |mesh: &usize| data.meshes[*mesh].lods[0].0.len() / 3 + MESH_COST;
        let costs = waiting.map(|(need, meshes)| {
            let cost: usize = meshes.iter().map(cost).sum();
            (need, cost, meshes.as_slice())
        });
        first_turns(costs.collect(), TURN_TRIANGLES)
    }

    /// Prepares all meshes again that bones have moved since the last time. If that returns true, the
    /// objects have to be placed again too.
    pub fn bend(&mut self, data: &SceneData) -> bool {
        let all: Vec<usize> = (0..self.blases.len()).collect();
        self.bend_some(data, &all)
    }

    /// The same for some of them.
    fn bend_some(&mut self, data: &SceneData, meshes: &[usize]) -> bool {
        let moved = |mesh: &&usize| self.blases[**mesh].pose != data.meshes[**mesh].pose;
        let moved: Vec<usize> = meshes.iter().filter(moved).copied().collect();
        if moved.is_empty() {
            return false;
        }
        wait_for_meshes(&self.device);
        for &mesh in &moved {
            self.blases[mesh].pose = data.meshes[mesh].pose;
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let blases = moved.iter().map(|&mesh| (mesh, &self.blases[mesh].blas));
        build_blases(&mut encoder, data, &blases.collect::<Vec<_>>());
        self.queue.submit([encoder.finish()]);
        wait_for_meshes(&self.device);
        true
    }

    /// Puts every object where it is at `time`. With `only_moving`, the others are still right.
    pub fn place(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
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
            let flags = match (
                self.blases[object.mesh].source.cutout,
                material.is_cut_out(),
            ) {
                (false, true) => wgpu::AccelerationStructureInstanceFlags::FORCE_NO_OPAQUE,
                (true, false) => wgpu::AccelerationStructureInstanceFlags::FORCE_OPAQUE,
                _ => wgpu::AccelerationStructureInstanceFlags::empty(),
            };
            let transform = scene_data::rows(object.transform_at(time));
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
        encoder.build_acceleration_structures([], [&self.tlas]);
    }
}

/// A mesh that rays can hit.
#[derive(Clone)]
struct Prepared {
    source: Arc<Mesh>,
    blas: wgpu::Blas,
    /// How detailed the version is that it was made from, in indices.
    detail: usize,
    /// What `MeshRange::pose` was. 0 if nothing bends it.
    pose: u64,
    is_posed: bool,
}

impl Prepared {
    fn key(&self) -> (*const Mesh, usize) {
        (Arc::as_ptr(&self.source), self.detail)
    }
}

/// A mesh that was prepared for a scene before this one. It is of use as long as someone has the mesh.
struct Resting {
    source: Weak<Mesh>,
    blas: wgpu::Blas,
    detail: usize,
    triangles: usize,
}

impl Resting {
    fn key(&self) -> (*const Mesh, usize) {
        (self.source.as_ptr(), self.detail)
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

fn create_meshes(device: &wgpu::Device, scene: &Scene, data: &SceneData) -> wgpu::Buffer {
    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
    gfx::buffer(device, "meshes", &mesh_places(scene, data), usage)
}

fn mesh_places(scene: &Scene, data: &SceneData) -> Vec<[u32; 4]> {
    (data.meshes.iter())
        .zip(&scene.meshes)
        .map(|(range, mesh)| {
            let two_sided = u32::from(mesh.two_sided);
            [range.lods[0].0.start, range.vertices.start, two_sided, 0]
        })
        .collect()
}

/// Prepares every mesh for tracing rays, except for those that are `known` or `resting` already.
fn create_blases(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &Scene,
    data: &SceneData,
    known: &[Prepared],
    resting: &[Resting],
) -> Vec<Prepared> {
    let known = known.iter().filter(|known| !known.is_posed);
    let known = known.map(|known| (known.key(), &known.blas));
    let resting = resting.iter().map(|resting| (resting.key(), &resting.blas));
    let known: HashMap<_, _> = known.chain(resting).collect();
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut has_built = false;
    let blases = (scene.meshes.iter().enumerate())
        .map(|(number, source)| {
            let mesh = &data.meshes[number];
            // A simpler version of a mesh has triangles of its own.
            let detail = mesh.lods[0].0.len();
            let blas = known.get(&(Arc::as_ptr(source), detail));
            let blas = blas.filter(|_| !mesh.is_posed);
            Prepared {
                source: source.clone(),
                blas: blas.map(|&blas| blas.clone()).unwrap_or_else(|| {
                    has_built = true;
                    create_blas(device, &mut encoder, data, number)
                }),
                detail,
                pose: mesh.pose,
                is_posed: mesh.is_posed,
            }
        })
        .collect();
    if has_built {
        queue.submit([encoder.finish()]);
        // Without this wait, the first picture of a large scene came out empty on Metal. A lost
        // device is noticed when the next frame is drawn.
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }
    blases
}

fn blas_size(data: &SceneData, mesh: usize) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    let mesh = &data.meshes[mesh];
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: mesh.vertices.len() as u32,
        index_format: Some(wgpu::IndexFormat::Uint32),
        index_count: Some(mesh.lods[0].0.len() as u32),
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
            descriptors: vec![blas_size(data, mesh)],
        },
    );
    build_blases(encoder, data, &[(mesh, &blas)]);
    blas
}

/// Together, they take less time than one after the other.
fn build_blases(
    encoder: &mut wgpu::CommandEncoder,
    data: &SceneData,
    blases: &[(usize, &wgpu::Blas)],
) {
    let sizes: Vec<_> = (blases.iter())
        .map(|(mesh, _)| blas_size(data, *mesh))
        .collect();
    let entries = blases.iter().zip(&sizes).map(|(&(mesh, blas), size)| {
        let mesh = &data.meshes[mesh];
        wgpu::BlasBuildEntry {
            blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size,
                vertex_buffer: &data.vertices,
                first_vertex: mesh.vertices.start,
                vertex_stride: size_of::<Vertex>() as u64,
                index_buffer: Some(&data.indices),
                first_index: Some(mesh.lods[0].0.start),
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        }
    });
    encoder.build_acceleration_structures(&entries.collect::<Vec<_>>(), []);
}

/// The meshes of those that need it most, until they cost more than `most`. At least one always has its
/// turn. Those that need it without end all have theirs, and take nothing from the others, who would
/// wait forever behind them. Each is how much it needs it, what it costs, and its meshes.
fn first_turns(mut waiting: Vec<(f32, usize, &[usize])>, most: usize) -> Vec<usize> {
    waiting.sort_by(|a, b| b.0.total_cmp(&a.0));
    let always = waiting.partition_point(|(need, ..)| need.is_infinite());
    let mut total = 0;
    let others = waiting[always..].iter().take_while(|(_, cost, _)| {
        let is_first = total == 0;
        total += cost;
        is_first || total <= most
    });
    let chosen = waiting[..always].iter().chain(others);
    chosen.flat_map(|(_, _, meshes)| *meshes).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_who_need_it_most_have_their_turn() {
        let waiting = vec![(0.1, 5, &[0, 1][..]), (2.0, 5, &[2]), (1.0, 5, &[3, 4])];
        assert_eq!(first_turns(waiting.clone(), 10), [2, 3, 4]);
        assert_eq!(first_turns(waiting.clone(), 100), [2, 3, 4, 0, 1]);
        assert_eq!(first_turns(waiting.clone(), 1), [2]);
        let near = [(f32::INFINITY, 5, &[5][..]), (f32::INFINITY, 5, &[6])];
        assert_eq!(first_turns([&near[..], &waiting].concat(), 1), [5, 6, 2]);
        assert!(first_turns(Vec::new(), 10).is_empty());
    }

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
        let mut world = World::new(&gpu.device, &gpu.queue, &first, &data);
        let mut go = |world: &mut World, scene: Scene| {
            let edit = data.edit(&gpu.device, &gpu.queue, &scene, 0.0, &Default::default());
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
