//! What rays can hit, for shaders that follow light through the scene.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slower but gives the same result.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use glam::Vec3;

use crate::{
    gfx,
    mesh::{Mesh, Vertex},
    scene::Scene,
    scene_data::{self, Edit, SceneData},
    voxels::{self, Subject},
};

/// What rays can hit. Must match the masks in rays.wgsl.
const GLOWING: u8 = 2;
const NOT_GLOWING: u8 = 1;
/// What is see-through.
const GLASS: u8 = 4;
/// Also set for what keeps rain and snow away. What moves would leave dry places behind, and trees don't.
const ROOF: u8 = 8;
/// The most triangles that stay prepared for scenes that aren't shown.
const MOST_RESTING: usize = 8_000_000;
/// How many triangles of characters are prepared again in one frame for those that take turns. Each of
/// their meshes counts as some more, because even a tiny one takes a while.
const TURN_TRIANGLES: usize = 200_000;
const MESH_COST: usize = 2_000;
/// How near characters are that always have a turn, in meters. Otherwise one could see that the shadows
/// on them lag behind. On a Mac they still do by a few frames, see `turn_aside`.
const ALWAYS_WITHIN: f32 = 6.0;

pub struct World {
    device: wgpu::Device,
    queue: wgpu::Queue,
    blases: Vec<Prepared>,
    /// From scenes before this one, the latest last. Preparing a large model takes a while.
    resting: Vec<Resting>,
    /// The patches that stand in for meshes of leaves, if they do.
    stand_ins: Option<StandIns>,
    pub tlas: wgpu::Tlas,
    /// Where each mesh starts, whether it is seen from both sides, and its first patch. Then how all
    /// patches look.
    pub meshes: wgpu::Buffer,
    /// The moment that `follow` last placed the objects for. `None` if the scene was edited.
    placed: Option<f32>,
    /// Characters that take turns are prepared beside what rays hit meanwhile, so that nothing has to
    /// wait. See `turn_aside`.
    pub turns_aside: bool,
    turns: Vec<Turn>,
}

/// Characters that are prepared again while frames go on.
struct Turn {
    /// Each with what `MeshRange::pose` was.
    meshes: Vec<(usize, u64)>,
    stage: Stage,
    /// Whether the graphics card is done with what this stage waits for.
    is_done: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// The spare ones are being prepared.
    Prepares,
    /// Rays hit the new ones, but frames that started before can still use the old ones.
    Rests,
}

/// Becomes true once the graphics card has done everything that it was given until now.
fn once_done(queue: &wgpu::Queue) -> Arc<AtomicBool> {
    let is_done = Arc::new(AtomicBool::new(false));
    let tell = is_done.clone();
    queue.on_submitted_work_done(move || tell.store(true, Ordering::Release));
    is_done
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
        simple_leaves: bool,
    ) -> Self {
        let stand_ins = simple_leaves.then(|| {
            let mut all = StandIns::default();
            all.edit(device, queue, scene);
            all
        });
        Self {
            device: device.clone(),
            queue: queue.clone(),
            blases: create_blases(device, queue, scene, data, &[], &[], stand_ins.as_ref()),
            resting: Vec::new(),
            tlas: create_tlas(device, scene),
            meshes: create_meshes(device, scene, data, stand_ins.as_ref()),
            stand_ins,
            placed: None,
            turns_aside: cfg!(target_vendor = "apple"),
            turns: Vec::new(),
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
    /// has to be bound again, and all objects placed again. Returns what the edit was for this: with simple
    /// leaves, another material can replace them while everything else is kept.
    pub fn edit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        data: &SceneData,
        edit: Edit,
    ) -> Edit {
        self.placed = None;
        // Nobody needs a mesh again that isn't in memory any more.
        self.resting
            .retain(|resting| resting.source.strong_count() > 0);
        let other_leaves =
            (self.stand_ins.as_mut()).is_some_and(|stand_ins| stand_ins.edit(device, queue, scene));
        let edit = match edit {
            Edit::Kept if other_leaves => Edit::Replaced,
            edit => edit,
        };
        if edit == Edit::ReplacedMeshes || other_leaves {
            self.turns.clear();
            let known = std::mem::take(&mut self.blases);
            let (stand_ins, resting) = (self.stand_ins.as_ref(), &self.resting);
            self.blases = create_blases(device, queue, scene, data, &known, resting, stand_ins);
            self.rest(known);
            self.meshes = create_meshes(device, scene, data, self.stand_ins.as_ref());
        }
        if edit != Edit::Kept {
            self.tlas = create_tlas(device, scene);
        }
        edit
    }

    /// Whether patches stand in for leaves.
    pub fn is_simple(&self) -> bool {
        self.stand_ins.is_some()
    }

    /// Keeps what was prepared and isn't in the scene now.
    fn rest(&mut self, known: Vec<Prepared>) {
        // One that bends looks like no other.
        let stiff = self.blases.iter().filter(|shown| shown.is_lasting());
        let shown: HashSet<_> = stiff.map(|shown| shown.key().0).collect();
        self.resting
            .retain(|resting| !shown.contains(&resting.key().0));
        let gone = known
            .into_iter()
            .filter(|known| known.is_lasting() && !shown.contains(&known.key().0));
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
        wait_for_meshes(device);
        self.turns.clear();
        let mut encoder = device.create_command_encoder(&Default::default());
        for &mesh in moved {
            self.blases[mesh].spare = None;
            if self.blases[mesh].stands_in {
                continue;
            }
            self.blases[mesh].blas = create_blas(device, &mut encoder, data, mesh);
            self.blases[mesh].detail = data.meshes[mesh].lods[0].0.len();
        }
        let meshes = mesh_places(scene, data, self.stand_ins.as_ref());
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
                if self.turns_aside {
                    self.turn_aside(data, &chosen)
                } else {
                    self.bend_some(data, &chosen)
                }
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
        let turning = self.turns.iter().flat_map(|turn| &turn.meshes);
        let turning: HashSet<usize> = turning.map(|(mesh, _)| *mesh).collect();
        let waited = |mesh: usize| match turning.contains(&mesh) {
            true => 0,
            false => data.meshes[mesh].pose.abs_diff(self.blases[mesh].pose),
        };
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
        self.turns.clear();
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

    /// What `MeshRange::pose` was for what rays hit now.
    #[cfg(test)]
    pub fn poses_shown(&self) -> Vec<u64> {
        self.blases.iter().map(|shown| shown.pose).collect()
    }

    /// Starts to prepare these meshes again beside the ones that rays hit, and shows those that are done.
    /// If that returns true, the objects have to be placed again. Waiting for the graphics card instead
    /// took a third of a frame with a crowd on a Mac.
    fn turn_aside(&mut self, data: &SceneData, meshes: &[usize]) -> bool {
        let mut shows = false;
        let blases = &mut self.blases;
        self.turns.retain_mut(|turn| {
            if !turn.is_done.load(Ordering::Acquire) {
                return true;
            }
            if turn.stage == Stage::Rests {
                return false;
            }
            for &(mesh, pose) in &turn.meshes {
                let shown = &mut blases[mesh];
                if let Some(spare) = &mut shown.spare {
                    std::mem::swap(&mut shown.blas, spare);
                    shown.pose = pose;
                }
            }
            turn.stage = Stage::Rests;
            turn.is_done = once_done(&self.queue);
            shows = true;
            true
        });
        let moved = |mesh: &&usize| self.blases[**mesh].pose != data.meshes[**mesh].pose;
        let moved: Vec<usize> = meshes.iter().filter(moved).copied().collect();
        if moved.is_empty() {
            return shows;
        }
        for &mesh in &moved {
            let spare = &mut self.blases[mesh].spare;
            spare.get_or_insert_with(|| empty_blas(&self.device, data, mesh));
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let spares = moved.iter().filter_map(|&mesh| {
            let spare = self.blases[mesh].spare.as_ref()?;
            Some((mesh, spare))
        });
        build_blases(&mut encoder, data, &spares.collect::<Vec<_>>());
        self.queue.submit([encoder.finish()]);
        let poses = moved.iter().map(|&mesh| (mesh, data.meshes[mesh].pose));
        self.turns.push(Turn {
            meshes: poses.collect(),
            stage: Stage::Prepares,
            is_done: once_done(&self.queue),
        });
        shows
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
            // Another mesh can have taken the place of one that bends.
            let may_change = object.motion.is_some()
                || !scene.changing_materials.is_empty()
                || self.turns_aside && self.blases[object.mesh].is_posed;
            if only_moving && !may_change {
                continue;
            }
            let material = &materials[object.material];
            let glows = material.emission > 0.0;
            // The mesh was prepared for its own material, but the object can have another.
            let flags = match (
                self.blases[object.mesh].source.cutout,
                material.is_cut_out(),
            ) {
                _ if self.blases[object.mesh].stands_in => {
                    wgpu::AccelerationStructureInstanceFlags::FORCE_OPAQUE
                }
                (false, true) => wgpu::AccelerationStructureInstanceFlags::FORCE_NO_OPAQUE,
                (true, false) => wgpu::AccelerationStructureInstanceFlags::FORCE_OPAQUE,
                _ => wgpu::AccelerationStructureInstanceFlags::empty(),
            };
            let transform = scene_data::rows(object.transform_at(time));
            let mesh = &self.blases[object.mesh];
            let roof = match object.motion.is_none() && mesh.pose == 0 && !mesh.stands_in {
                true => ROOF,
                false => 0,
            };
            self.tlas[index] = Some(wgpu::TlasInstance::new(
                &self.blases[object.mesh].blas,
                bytemuck::cast(transform),
                index as u32,
                roof | match (material.see_through, glows) {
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
    /// Where the next shape is prepared, for characters that take turns.
    spare: Option<wgpu::Blas>,
    /// How detailed the version is that it was made from, in indices.
    detail: usize,
    /// What `MeshRange::pose` was. 0 if nothing bends it.
    pose: u64,
    is_posed: bool,
    /// It is made of patches: see `StandIns`.
    stands_in: bool,
}

impl Prepared {
    /// Whether it can be used again for the same mesh.
    fn is_lasting(&self) -> bool {
        !self.is_posed && !self.stands_in
    }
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

/// What rays hit instead of meshes of leaves: see `voxels::Patches`.
#[derive(Default)]
struct StandIns {
    made: Vec<StandIn>,
    /// Which of them stands in for a mesh, and its first patch among those of all.
    meshes: HashMap<usize, (usize, usize)>,
}

struct StandIn {
    subject: Subject,
    looks: Vec<[u32; 2]>,
    /// None if nothing of the leaves can be seen.
    blas: Option<wgpu::Blas>,
}

impl StandIns {
    /// Follows an edit. What didn't change is kept. Returns true if anything did.
    fn edit(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> bool {
        let leaves = voxels::leaves(scene);
        let before = (self.made.len(), self.meshes.clone());
        (self.made).retain(|made| leaves.iter().any(|(_, subject)| *subject == made.subject));
        let mut new: Vec<Subject> = Vec::new();
        for (_, subject) in &leaves {
            if !new.contains(subject) && self.made.iter().all(|made| made.subject != *subject) {
                new.push(subject.clone());
            }
        }
        let has_new = !new.is_empty();
        let mut encoder = device.create_command_encoder(&Default::default());
        let patches = voxels::patches(&new);
        for (subject, patches) in new.into_iter().zip(patches) {
            let blas = (!patches.looks.is_empty())
                .then(|| create_patches(device, &mut encoder, &patches.corners));
            self.made.push(StandIn {
                subject,
                looks: patches.looks,
                blas,
            });
        }
        queue.submit([encoder.finish()]);
        wait_for_meshes(device);
        let mut first = 0;
        let firsts: Vec<usize> = (self.made.iter())
            .map(|made| {
                first += made.looks.len();
                first - made.looks.len()
            })
            .collect();
        self.meshes.clear();
        for (mesh, subject) in leaves {
            let place = self.made.iter().position(|made| made.subject == subject);
            if let Some(place) = place.filter(|&place| self.made[place].blas.is_some()) {
                self.meshes.insert(mesh, (place, firsts[place]));
            }
        }
        has_new || before != (self.made.len(), self.meshes.clone())
    }

    fn blas(&self, mesh: usize) -> Option<&wgpu::Blas> {
        self.made[self.meshes.get(&mesh)?.0].blas.as_ref()
    }
}

fn create_patches(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    corners: &[[f32; 3]],
) -> wgpu::Blas {
    let size = wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: corners.len() as u32,
        index_format: None,
        index_count: None,
        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
    };
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("patches"),
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    );
    let usage = wgpu::BufferUsages::BLAS_INPUT;
    let buffer = gfx::buffer(device, "patches", corners, usage);
    let entry = wgpu::BlasBuildEntry {
        blas: &blas,
        geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
            size: &size,
            vertex_buffer: &buffer,
            first_vertex: 0,
            vertex_stride: 12,
            index_buffer: None,
            first_index: None,
            transform_buffer: None,
            transform_buffer_offset: None,
        }]),
    };
    encoder.build_acceleration_structures([&entry], []);
    blas
}

fn create_meshes(
    device: &wgpu::Device,
    scene: &Scene,
    data: &SceneData,
    stand_ins: Option<&StandIns>,
) -> wgpu::Buffer {
    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
    let mut all = mesh_places(scene, data, stand_ins);
    // The looks of the patches come after the meshes, because rays already read as many buffers as
    // they may.
    let made = stand_ins.iter().flat_map(|all| &all.made);
    let looks: Vec<_> = made.flat_map(|made| &made.looks).collect();
    all.extend((looks.chunks(2)).map(|two| {
        let second = two.get(1).map_or([0; 2], |look| **look);
        [two[0][0], two[0][1], second[0], second[1]]
    }));
    gfx::buffer(device, "meshes", &all, usage)
}

/// Where each mesh starts, whether it is seen from both sides, and its first patch, or 0. The patches are
/// counted from the start of the buffer, two in each place.
fn mesh_places(scene: &Scene, data: &SceneData, stand_ins: Option<&StandIns>) -> Vec<[u32; 4]> {
    (data.meshes.iter().enumerate())
        .zip(&scene.meshes)
        .map(|((number, range), mesh)| {
            let two_sided = u32::from(mesh.two_sided);
            let patches = stand_ins.and_then(|all| all.meshes.get(&number));
            let patches = patches.map_or(0, |(_, first)| data.meshes.len() * 2 + first);
            let first = range.lods[0].0.start;
            [first, range.vertices.start, two_sided, patches as u32]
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
    stand_ins: Option<&StandIns>,
) -> Vec<Prepared> {
    let known = known.iter().filter(|known| known.is_lasting());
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
            let stand_in = stand_ins.and_then(|all| all.blas(number));
            let blas = stand_in.or(blas.copied());
            Prepared {
                source: source.clone(),
                blas: blas.cloned().unwrap_or_else(|| {
                    has_built = true;
                    create_blas(device, &mut encoder, data, number)
                }),
                spare: None,
                detail,
                pose: mesh.pose,
                is_posed: mesh.is_posed,
                stands_in: stand_in.is_some(),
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
    let blas = empty_blas(device, data, mesh);
    build_blases(encoder, data, &[(mesh, &blas)]);
    blas
}

/// Room for a mesh that still has to be prepared.
fn empty_blas(device: &wgpu::Device, data: &SceneData, mesh: usize) -> wgpu::Blas {
    device.create_blas(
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
    )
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
        let mut world = World::new(&gpu.device, &gpu.queue, &first, &data, false);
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
