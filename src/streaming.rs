//! The meshes on the graphics card, and which of them are whole.
//!
//! In a large world most meshes are far away, and only their simplest versions are drawn. With
//! streaming, those stay on the graphics card for all meshes, so that a distant tower is always
//! there. The detailed ones share a pool. A mesh is in it from the version that the camera needs on,
//! without the more detailed ones, which most objects never get close enough for.

use std::{collections::HashMap, ops::Range, sync::Arc};

use glam::Vec3;
use wgpu::BufferUsages as Usage;

use crate::{
    instancing::Repeats,
    mesh::{Mesh, Vertex},
    scene::{Object, Scene},
    scene_data::{Keeping, MeshRange, Repeated, RepeatedPart, rows},
};

/// The most memory for detailed versions, in bytes.
const POOL: u64 = if cfg!(test) { 8 << 20 } else { 256 << 20 };
/// Smaller meshes are always whole, in bytes.
const SMALL: u64 = 32 << 10;
/// How much is sent in each frame, in bytes. A single mesh can be more.
const EACH_FRAME: u64 = 8 << 20;
/// How much more exact than needed a mesh comes, so that small steps of the camera change nothing.
const MORE_URGENT: f32 = 1.25;

/// The buffers with every mesh.
pub struct Geometry {
    pub vertices: wgpu::Buffer,
    pub uvs: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub meshes: Vec<MeshRange>,
    pub streaming: Option<Streaming>,
}

/// Where the camera is, and how far a surface may be from the real one for each meter from it.
#[derive(Clone, Copy, PartialEq)]
pub struct View {
    pub position: Vec3,
    pub detail: f32,
    /// Objects can move closer.
    pub time: f32,
}

/// A mesh that comes and goes.
struct Streamed {
    mesh: usize,
    /// What it is when it has no place in the pool.
    simple: Range<u32>,
    simple_vertices: Range<u32>,
    /// How many vertices and indices it has from each version on.
    sizes: Vec<[u64; 2]>,
    /// How far each version is from the full mesh, as a part of how far the simplest is.
    errors: Vec<f32>,
    /// Its places in the pool, if it has any.
    places: Option<[Range<u32>; 2]>,
}

impl Streamed {
    fn simplest(&self) -> usize {
        self.sizes.len() - 1
    }

    /// The simplest version that looks right, for what `Streaming::urgency` says.
    fn needed(&self, urgency: f32) -> usize {
        let fits = |error: &f32| error * urgency <= 1.0;
        self.errors.iter().rposition(fits).unwrap_or(0)
    }
}

pub struct Streaming {
    meshes: Vec<Streamed>,
    /// The place of each mesh of the scene in `meshes`.
    numbers: Vec<Option<usize>>,
    vertices: Pool,
    indices: Pool,
    /// What the meshes were last chosen for. `None` if some are still on their way.
    settled: Option<View>,
    /// Nothing was sent yet. After an edit, everything has to come back at once.
    is_new: bool,
    /// Objects were somewhere else the last time.
    is_edited: bool,
    /// Made when the camera moves while nobody edits the scene.
    places: Option<Places>,
}

/// Hands out parts of a buffer.
struct Pool {
    all: Range<u32>,
    /// In order, and never empty.
    taken: Vec<Range<u32>>,
}

impl Pool {
    fn take(&mut self, length: u32) -> Option<Range<u32>> {
        let mut start = self.all.start;
        for (index, taken) in self.taken.iter().enumerate() {
            if taken.start - start >= length {
                self.taken.insert(index, start..start + length);
                return Some(start..start + length);
            }
            start = taken.end;
        }
        if self.all.end - start < length {
            return None;
        }
        self.taken.push(start..start + length);
        Some(start..start + length)
    }

    #[cfg(test)]
    fn room(&self) -> u64 {
        let taken: usize = self.taken.iter().map(ExactSizeIterator::len).sum();
        self.all.len() as u64 - taken as u64
    }

    fn give_back(&mut self, part: &Range<u32>) {
        self.taken.retain(|taken| taken != part);
    }

    /// Undoes `give_back`.
    fn put_back(&mut self, part: Range<u32>) {
        let place = self.taken.partition_point(|taken| taken.start < part.start);
        self.taken.insert(place, part);
    }
}

const VERTEX_BYTES: u64 = (size_of::<Vertex>() + size_of::<[f32; 2]>()) as u64;

/// How many vertices and indices a whole mesh has.
fn lengths(mesh: &Mesh) -> [u64; 2] {
    let simpler = mesh.lods.iter().map(|lod| lod.indices.len());
    let indices = mesh.indices.len() + simpler.sum::<usize>();
    [mesh.vertices.len() as u64, indices as u64]
}

fn bytes([vertices, indices]: [u64; 2]) -> u64 {
    vertices * VERTEX_BYTES + indices * 4
}

/// How many vertices and indices a mesh has from each version on, without the more detailed ones.
fn sizes(mesh: &Mesh) -> Vec<[u64; 2]> {
    let mut seen = vec![false; mesh.vertices.len()];
    let mut size = [0; 2];
    let simpler = mesh.lods.iter().map(|lod| &lod.indices);
    let versions: Vec<_> = std::iter::once(&mesh.indices).chain(simpler).collect();
    let mut sizes: Vec<_> = (versions.iter().rev())
        .map(|indices| {
            for &index in *indices {
                size[0] += u64::from(!std::mem::replace(&mut seen[index as usize], true));
            }
            size[1] += indices.len() as u64;
            size
        })
        .collect();
    sizes.reverse();
    sizes
}

/// A mesh without its most detailed versions, and without what only those use.
struct Piece {
    vertices: Vec<Vertex>,
    uvs: Vec<[f32; 2]>,
    /// Of each version, from the most detailed on.
    indices: Vec<Vec<u32>>,
}

impl Piece {
    fn new(mesh: &Mesh, finest: usize) -> Self {
        let simpler = mesh.lods.iter().map(|lod| &lod.indices);
        let versions = std::iter::once(&mesh.indices).chain(simpler).skip(finest);
        let all = uvs(mesh);
        let mut known = vec![u32::MAX; mesh.vertices.len()];
        let (mut vertices, mut places) = (Vec::new(), Vec::new());
        let indices = versions
            .map(|indices| {
                let own = indices.iter().map(|&index| {
                    let place = &mut known[index as usize];
                    if *place == u32::MAX {
                        *place = vertices.len() as u32;
                        vertices.push(mesh.vertices[index as usize]);
                        places.push(all[index as usize]);
                    }
                    *place
                });
                own.collect()
            })
            .collect();
        Self {
            vertices,
            uvs: places,
            indices,
        }
    }
}

/// The places on the images, one for each vertex.
fn uvs(mesh: &Mesh) -> Vec<[f32; 2]> {
    let mut uvs = mesh.uvs.clone();
    uvs.resize(mesh.vertices.len(), [0.0; 2]);
    uvs
}

impl Geometry {
    /// With `Keeping::Near`, large meshes start as their simplest version. With `Keeping::Once`,
    /// `repeats` has what was found in each mesh.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        keeping: Keeping,
        repeats: &[Option<Arc<Repeats>>],
    ) -> Self {
        let streams = keeping == Keeping::Near;
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut places = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut meshes = Vec::new();
        let mut streamed = Vec::new();
        let mut numbers = Vec::new();
        let mut reaches = HashMap::new();
        for one in &scene.characters {
            reaches.extend(one.meshes.iter().map(|&mesh| (mesh, one.reach)));
        }
        for (number, mesh) in scene.meshes.iter().enumerate() {
            let reach = reaches.get(&number).copied();
            let first_vertex = vertices.len() as u32;
            let mut add = |new: &[u32]| {
                let first = indices.len() as u32;
                indices.extend_from_slice(new);
                first..indices.len() as u32
            };
            let simplest = mesh.lods.last().filter(|_| streams);
            let simplest = simplest.filter(|_| reach.is_none() && bytes(lengths(mesh)) > SMALL);
            let mut lods = Vec::new();
            let mut finest = 0;
            let mut repeated = None;
            let mut end = None;
            let repeats = repeats.get(number).and_then(Option::as_ref);
            if let Some(simplest) = simplest {
                finest = mesh.lods.len();
                let piece = Piece::new(mesh, mesh.lods.len());
                vertices.extend(piece.vertices);
                places.extend(piece.uvs);
                let range = add(&piece.indices[0]);
                let errors = std::iter::once(0.0).chain(mesh.lods.iter().map(|lod| lod.error));
                lods.extend(errors.map(|error| (range.clone(), error)));
                let part = |(_, error): &(_, f32)| error / simplest.error.max(1e-9);
                numbers.push(Some(streamed.len()));
                streamed.push(Streamed {
                    mesh: number,
                    simple: range,
                    simple_vertices: first_vertex..vertices.len() as u32,
                    sizes: sizes(mesh),
                    errors: lods.iter().map(part).collect(),
                    places: None,
                });
            } else if let Some(repeats) = repeats.filter(|_| reach.is_none()) {
                vertices.extend_from_slice(&repeats.far.vertices);
                places.extend(uvs(&repeats.far));
                let far = repeats.far.lods.iter();
                let far: Vec<_> = far.map(|lod| (add(&lod.indices), lod.error)).collect();
                lods.extend(
                    repeats
                        .errors
                        .iter()
                        .map(|error| (far[0].0.clone(), *error)),
                );
                lods.extend(far);
                numbers.push(None);
                end = Some(vertices.len() as u32);
                let parts = repeats.parts.iter().map(|part| {
                    let first_vertex = vertices.len() as u32;
                    vertices.extend_from_slice(&part.mesh.vertices);
                    places.extend(uvs(&part.mesh));
                    let mut lods = vec![add(&part.mesh.indices)];
                    let simpler = part.mesh.lods.iter().take(repeats.errors.len() - 1);
                    lods.extend(simpler.map(|lod| add(&lod.indices)));
                    let last = lods[lods.len() - 1].clone();
                    lods.resize(repeats.errors.len(), last);
                    RepeatedPart {
                        lods,
                        first_vertex,
                        places: part.places.iter().map(|place| rows(*place)).collect(),
                    }
                });
                repeated = Some(Repeated {
                    parts: parts.collect(),
                    lods: repeats.errors.len(),
                });
            } else {
                vertices.extend_from_slice(&mesh.vertices);
                places.extend(uvs(mesh));
                lods.push((add(&mesh.indices), 0.0));
                lods.extend(mesh.lods.iter().map(|lod| (add(&lod.indices), lod.error)));
                numbers.push(None);
            }
            let (center, radius) = reach.unwrap_or_else(|| mesh.bounds());
            let own_vertices = first_vertex..end.unwrap_or(vertices.len() as u32);
            if reach.is_some() {
                // Room for where they were in the previous frame.
                vertices.extend_from_slice(&mesh.vertices);
                places.extend(uvs(mesh));
            }
            meshes.push(MeshRange {
                center,
                radius,
                lods,
                vertices: own_vertices,
                cutout: mesh.cutout,
                finest,
                is_posed: reach.is_some(),
                pose: 0,
                repeated,
            });
        }

        // The pool is as large as all meshes that come and go, or as the limit if they are more.
        let sizes = streamed.iter().map(|mesh| mesh.sizes[0]);
        let (mut total, mut largest) = ([0u64; 2], [0u64; 2]);
        for size in sizes {
            for part in 0..2 {
                total[part] += size[part];
                largest[part] = largest[part].max(size[part]);
            }
        }
        let share = (POOL as f64 / bytes(total).max(1) as f64).min(1.0);
        let start = [vertices.len() as u32, indices.len() as u32];
        let most = device.limits().max_storage_buffer_binding_size;
        let most = [most / size_of::<Vertex>() as u64, most / 4];
        let room: [u64; 2] = std::array::from_fn(|part| {
            let wanted = ((total[part] as f64 * share) as u64).max(largest[part]);
            // Where even one doesn't fit, the simplest versions have to do.
            wanted.min(most[part].saturating_sub(u64::from(start[part])))
        });
        let [vertex_end, index_end] = [0, 1].map(|part: usize| u64::from(start[part]) + room[part]);

        let mut usage = Usage::STORAGE | Usage::COPY_DST;
        if device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        {
            usage |= Usage::BLAS_INPUT;
        }
        let buffer = |label, contents: &[u8], size: u64, usage| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                // An empty buffer can't be bound.
                size: size.max(32),
                usage,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, contents);
            buffer
        };
        let vertex = size_of::<Vertex>() as u64;
        Self {
            vertices: buffer(
                "vertices",
                bytemuck::cast_slice(&vertices),
                vertex_end * vertex,
                usage | Usage::VERTEX,
            ),
            uvs: buffer(
                "uvs",
                bytemuck::cast_slice(&places),
                vertex_end * 8,
                Usage::STORAGE | Usage::COPY_DST,
            ),
            indices: buffer(
                "indices",
                bytemuck::cast_slice(&indices),
                index_end * 4,
                usage | Usage::INDEX,
            ),
            meshes,
            streaming: streams.then(|| Streaming {
                meshes: streamed,
                numbers,
                vertices: Pool {
                    all: start[0]..vertex_end as u32,
                    taken: Vec::new(),
                },
                indices: Pool {
                    all: start[1]..index_end as u32,
                    taken: Vec::new(),
                },
                settled: None,
                is_new: true,
                is_edited: true,
                places: None,
            }),
        }
    }
}

/// How large the parts of the world are that objects are sorted into, in meters.
const CELL: f32 = 512.0;

/// How large an object is, and how far its simplest version is from it.
#[derive(Clone, Copy)]
struct Ball {
    center: Vec3,
    radius: f32,
    error: f32,
}

impl Ball {
    fn of(object: &Object, mesh: &MeshRange, time: f32) -> Self {
        let place = object.transform_at(time);
        let axes = [place.x_axis, place.y_axis, place.z_axis].map(|axis| axis.length_squared());
        let scale = axes.into_iter().fold(0.0, f32::max).sqrt();
        Self {
            center: place.transform_point3(mesh.center),
            radius: mesh.radius * scale,
            error: mesh.lods.last().map_or(0.0, |(_, error)| *error) * scale,
        }
    }

    fn urgency(&self, view: View) -> f32 {
        let distance = (self.center.distance(view.position) - self.radius).max(0.1);
        self.error / (view.detail * distance).max(1e-9)
    }
}

/// The objects with one mesh in one part of the world.
struct Cell {
    /// Of the mesh in `Streaming::meshes`.
    number: usize,
    low: Vec3,
    high: Vec3,
    /// The largest of each.
    radius: f32,
    error: f32,
    balls: Range<usize>,
}

/// Where the objects are, to find the closest without going through all of them.
struct Places {
    /// The objects that move, which can be anywhere.
    moving: Vec<usize>,
    cells: Vec<Cell>,
    balls: Vec<Ball>,
}

impl Places {
    fn new(moving: Vec<usize>, mut all: Vec<(usize, Ball)>) -> Self {
        let cell = |(number, ball): &(usize, Ball)| {
            let place = (ball.center / CELL).floor().as_ivec3();
            (*number, place.x, place.z)
        };
        all.sort_unstable_by_key(cell);
        let mut cells = Vec::new();
        let mut first = 0;
        for group in all.chunk_by(|a, b| cell(a) == cell(b)) {
            let balls = || group.iter().map(|(_, ball)| ball);
            cells.push(Cell {
                number: group[0].0,
                low: balls()
                    .map(|ball| ball.center)
                    .fold(Vec3::INFINITY, Vec3::min),
                high: (balls().map(|ball| ball.center)).fold(Vec3::NEG_INFINITY, Vec3::max),
                radius: balls().map(|ball| ball.radius).fold(0.0, f32::max),
                error: balls().map(|ball| ball.error).fold(0.0, f32::max),
                balls: first..first + group.len(),
            });
            first += group.len();
        }
        Self {
            moving,
            cells,
            balls: all.into_iter().map(|(_, ball)| ball).collect(),
        }
    }

    /// Raises what is in `urgent` to the most urgent object of each mesh.
    fn find(&self, view: View, urgent: &mut [f32]) {
        let most = |cell: &Cell| {
            let closest = view.position.clamp(cell.low, cell.high);
            let ball = Ball {
                center: closest,
                radius: cell.radius,
                error: cell.error,
            };
            ball.urgency(view)
        };
        for cells in self.cells.chunk_by(|a, b| a.number == b.number) {
            let known = &mut urgent[cells[0].number];
            let mut order: Vec<_> = cells.iter().map(|cell| (most(cell), cell)).collect();
            order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            for (most, cell) in order {
                if most <= *known {
                    break;
                }
                let balls = self.balls[cell.balls.clone()].iter();
                *known = balls.map(|ball| ball.urgency(view)).fold(*known, f32::max);
            }
        }
    }
}

impl Streaming {
    /// How urgent each mesh is: above 1 if its simplest version looks different from the camera.
    fn urgency(&mut self, scene: &Scene, meshes: &[MeshRange], view: View) -> Vec<f32> {
        let mut urgent = vec![0.0f32; self.meshes.len()];
        let ball = |object: &Object| {
            let number = self.numbers[object.mesh]?;
            Some((number, Ball::of(object, &meshes[object.mesh], view.time)))
        };
        // While someone edits the scene, sorting everything would take longer than looking at it.
        if std::mem::take(&mut self.is_edited) {
            for (number, ball) in scene.objects.iter().filter_map(ball) {
                urgent[number] = urgent[number].max(ball.urgency(view));
            }
            return urgent;
        }
        let places = self.places.get_or_insert_with(|| {
            let (moving, still) =
                (0..scene.objects.len()).partition(|index| scene.objects[*index].motion.is_some());
            let still: Vec<usize> = still;
            let still = still.iter().map(|index| &scene.objects[*index]);
            Places::new(moving, still.filter_map(ball).collect())
        });
        for (number, ball) in
            (places.moving.iter()).filter_map(|index| ball(&scene.objects[*index]))
        {
            urgent[number] = urgent[number].max(ball.urgency(view));
        }
        places.find(view, &mut urgent);
        urgent
    }

    /// Call when objects are somewhere else, or there are others.
    pub fn objects_changed(&mut self) {
        self.settled = None;
        self.places = None;
        self.is_edited = true;
    }

    /// From which version on each mesh should be there. If not everything that the camera could tell
    /// fits, all of it gets a little simpler, rather than some of it a lot. Returns by how much too.
    fn goals(&self, urgent: &[f32]) -> (Vec<usize>, f32) {
        let pools = [&self.vertices, &self.indices].map(|pool| pool.all.len() as u64);
        let sum = |goal: &dyn Fn(usize) -> usize| {
            let mut sum = [0; 2];
            for (number, streamed) in self.meshes.iter().enumerate() {
                let goal = goal(number);
                if goal < streamed.simplest() {
                    sum = [0, 1].map(|part: usize| sum[part] + streamed.sizes[goal][part]);
                }
            }
            sum
        };
        let all = sum(&|_| 0);
        // With gaps in between, a pool can't be filled to the last place.
        let room = match all[0] <= pools[0] && all[1] <= pools[1] {
            true => pools,
            false => pools.map(|pool| pool / 10 * 9),
        };
        let mut exact = 1.0;
        loop {
            // A little more than needed, or the next step of the camera could need something new again.
            let goal =
                |number: usize| self.meshes[number].needed(urgent[number] * exact * MORE_URGENT);
            let sum = sum(&goal);
            if sum[0] <= room[0] && sum[1] <= room[1] || exact < 1e-9 {
                return ((0..self.meshes.len()).map(goal).collect(), exact);
            }
            // In steps, so that it stays the same while the camera moves a little.
            exact /= MORE_URGENT;
        }
    }

    /// Brings the meshes that the camera is close to, and lets others go for them. Gives the meshes that
    /// have another place now. With `all`, nothing waits for the next frame, as for a single picture.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        buffers: [&wgpu::Buffer; 3],
        scene: &Scene,
        meshes: &mut [MeshRange],
        view: View,
        all: bool,
    ) -> Vec<usize> {
        let near = |known: View| {
            known.detail == view.detail
                && known.position.distance(view.position) < 0.5
                && (known.time - view.time).abs() < 0.25
        };
        if self.settled.is_some_and(near) {
            return Vec::new();
        }
        let all = all || std::mem::take(&mut self.is_new);
        let urgent = self.urgency(scene, meshes, view);
        let (changed, is_complete) = self.choose(meshes, &urgent, all);
        self.settled = is_complete.then_some(view);
        // Only now, because a place can change hands more than once.
        for &number in &changed {
            let streamed = &self.meshes[number];
            if let Some(places) = &streamed.places {
                let finest = meshes[streamed.mesh].finest;
                load(queue, buffers, &scene.meshes[streamed.mesh], finest, places);
            }
        }
        changed
            .into_iter()
            .map(|number| self.meshes[number].mesh)
            .collect()
    }

    /// Gives each mesh the versions that it needs, as far as there is room. Returns which ones changed,
    /// and false if more have to follow in the next frames.
    fn choose(
        &mut self,
        meshes: &mut [MeshRange],
        urgent: &[f32],
        all: bool,
    ) -> (Vec<usize>, bool) {
        let (goals, exact) = self.goals(urgent);
        let mut order: Vec<_> = (0..self.meshes.len()).collect();
        order.sort_by(|a, b| urgent[*b].total_cmp(&urgent[*a]));
        // What has more than it should only shrinks once others need the room. The least urgent is last.
        let mut too_fine: Vec<_> = (order.iter().copied())
            .filter(|number| meshes[self.meshes[*number].mesh].finest < goals[*number])
            .collect();
        let missing = order.into_iter().filter(|number| {
            let streamed = &self.meshes[*number];
            streamed.needed(urgent[*number] * exact) < meshes[streamed.mesh].finest
        });
        let missing: Vec<_> = missing.collect();
        let mut changed = Vec::new();
        let mut is_complete = true;
        let mut sent = 0;
        for number in missing {
            let sizes = self.meshes[number].sizes.clone();
            let goal = goals[number];
            if !all && sent > 0 && sent + bytes(sizes[goal]) > EACH_FRAME {
                is_complete = false;
                break;
            }
            let has_place = loop {
                if self.place(number, goal, meshes) {
                    break true;
                }
                let Some(other) = too_fine.pop() else {
                    break false;
                };
                self.place(other, goals[other], meshes);
                if goals[other] < self.meshes[other].simplest() {
                    sent += bytes(self.meshes[other].sizes[goals[other]]);
                }
                changed.push(other);
            };
            // All gaps can be too small for it, but maybe not for a simpler version.
            let held = meshes[self.meshes[number].mesh].finest;
            let found = match has_place {
                true => Some(goal),
                false => (goal + 1..held).find(|finest| self.place(number, *finest, meshes)),
            };
            if let Some(finest) = found {
                sent += bytes(sizes[finest]);
                changed.push(number);
            }
        }
        changed.sort_unstable();
        changed.dedup();
        (changed, is_complete)
    }

    /// Finds a place for a mesh from one of its versions on, and gives back the one it had. Changes
    /// nothing if there is none. The simplest version always has a place.
    fn place(&mut self, number: usize, finest: usize, meshes: &mut [MeshRange]) -> bool {
        let Self {
            vertices, indices, ..
        } = self;
        let streamed = &mut self.meshes[number];
        let mesh = &mut meshes[streamed.mesh];
        let old = streamed.places.take();
        if let Some([old_vertices, old_indices]) = &old {
            vertices.give_back(old_vertices);
            indices.give_back(old_indices);
        }
        if finest == streamed.simplest() {
            for (range, _) in &mut mesh.lods {
                *range = streamed.simple.clone();
            }
            mesh.vertices = streamed.simple_vertices.clone();
            mesh.finest = finest;
            return true;
        }
        let size = streamed.sizes[finest];
        let own_vertices = vertices.take(size[0] as u32);
        let own_indices = indices.take(size[1] as u32);
        let (Some(own_vertices), Some(own_indices)) = (&own_vertices, &own_indices) else {
            if let Some(own) = &own_vertices {
                vertices.give_back(own);
            }
            if let Some(own) = &own_indices {
                indices.give_back(own);
            }
            if let Some([old_vertices, old_indices]) = &old {
                vertices.put_back(old_vertices.clone());
                indices.put_back(old_indices.clone());
            }
            streamed.places = old;
            return false;
        };
        // Each starts where what the simpler ones need is still to come.
        let end = own_indices.end;
        let simpler = |version: usize| streamed.sizes.get(version).map_or(0, |size| size[1] as u32);
        for (version, (range, _)) in mesh.lods.iter_mut().enumerate() {
            // The more detailed ones aren't there.
            let version = version.max(finest);
            *range = end - simpler(version)..end - simpler(version + 1);
        }
        mesh.vertices = own_vertices.clone();
        mesh.finest = finest;
        streamed.places = Some([own_vertices.clone(), own_indices.clone()]);
        true
    }
}

/// Sends a mesh to its places, from one of its versions on.
fn load(
    queue: &wgpu::Queue,
    [vertex_buffer, uv_buffer, index_buffer]: [&wgpu::Buffer; 3],
    mesh: &Arc<Mesh>,
    finest: usize,
    [vertices, indices]: &[Range<u32>; 2],
) {
    let piece = Piece::new(mesh, finest);
    let first = u64::from(vertices.start);
    let at = first * size_of::<Vertex>() as u64;
    queue.write_buffer(vertex_buffer, at, bytemuck::cast_slice(&piece.vertices));
    queue.write_buffer(uv_buffer, first * 8, bytemuck::cast_slice(&piece.uvs));
    let at = u64::from(indices.start) * 4;
    let all = piece.indices.concat();
    queue.write_buffer(index_buffer, at, bytemuck::cast_slice(&all));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pool_fills_its_gaps() {
        let mut pool = Pool {
            all: 10..40,
            taken: Vec::new(),
        };
        let [a, b, c] = [10, 10, 10].map(|length| pool.take(length).unwrap());
        assert_eq!([&a, &b, &c], [&(10..20), &(20..30), &(30..40)]);
        assert_eq!(pool.take(1), None);
        pool.give_back(&b);
        assert_eq!(pool.take(11), None);
        assert_eq!(pool.take(4), Some(20..24));
        assert_eq!(pool.take(6), Some(24..30));
        pool.give_back(&a);
        assert_eq!(pool.take(10), Some(10..20));
    }

    fn ball() -> Mesh {
        crate::mesh::bumpy_sphere(70, |d| 1.0 + 0.1 * (d.x * 5.0).sin() * (d.y * 4.0).cos())
            .with_lods()
    }

    #[test]
    fn a_mesh_without_its_detailed_versions_looks_the_same_from_there_on() {
        let mesh = ball();
        let sizes = sizes(&mesh);
        assert!(sizes.len() > 3);
        for (finest, size) in sizes.iter().enumerate() {
            let piece = Piece::new(&mesh, finest);
            let indices: usize = piece.indices.iter().map(Vec::len).sum();
            assert_eq!(*size, [piece.vertices.len() as u64, indices as u64]);
            assert_eq!(piece.uvs.len(), piece.vertices.len());
            let versions =
                std::iter::once(&mesh.indices).chain(mesh.lods.iter().map(|l| &l.indices));
            for (own, all) in piece.indices.iter().zip(versions.skip(finest)) {
                let places = |vertices: &[Vertex], indices: &[u32]| -> Vec<_> {
                    let places = indices.iter().map(|i| vertices[*i as usize].position);
                    places.collect()
                };
                assert!(places(&piece.vertices, own) == places(&mesh.vertices, all));
            }
        }
        assert!(bytes(sizes[1]) < bytes(sizes[0]) * 2 / 3);
    }

    /// Many balls that share a pool with room for this many whole ones.
    fn streaming(count: usize, room: u64) -> (Streaming, Vec<MeshRange>) {
        let mesh = ball();
        let sizes = sizes(&mesh);
        let simplest = mesh.lods.last().unwrap();
        let errors: Vec<_> = (std::iter::once(0.0))
            .chain(mesh.lods.iter().map(|lod| lod.error))
            .collect();
        let ranges = (0..count)
            .map(|_| MeshRange {
                lods: errors.iter().map(|error| (0..3, *error)).collect(),
                vertices: 0..3,
                cutout: false,
                center: Vec3::ZERO,
                radius: 1.0,
                finest: mesh.lods.len(),
                is_posed: false,
                pose: 0,
                repeated: None,
            })
            .collect();
        let meshes = (0..count)
            .map(|mesh| Streamed {
                mesh,
                simple: 0..3,
                simple_vertices: 0..3,
                sizes: sizes.clone(),
                errors: errors.iter().map(|error| error / simplest.error).collect(),
                places: None,
            })
            .collect();
        let pool = |part: usize| Pool {
            all: 100..100 + (sizes[0][part] * room) as u32,
            taken: Vec::new(),
        };
        let streaming = Streaming {
            meshes,
            numbers: (0..count).map(Some).collect(),
            vertices: pool(0),
            indices: pool(1),
            settled: None,
            is_new: false,
            is_edited: false,
            places: None,
        };
        (streaming, ranges)
    }

    #[test]
    fn only_the_versions_that_the_camera_needs_take_room() {
        let random = &mut crate::random::Random::new(3);
        let (mut streaming, mut meshes) = streaming(40, 6);
        let mut coarser = 0;
        for _ in 0..200 {
            let urgent: Vec<_> = (0..40)
                .map(|_| 40.0f32.powf(random.between(-2.0, 1.2)))
                .collect();
            let before = meshes.clone();
            let (changed, is_complete) = streaming.choose(&mut meshes, &urgent, true);
            assert!(is_complete);
            let mut taken = [0; 2];
            for (number, (streamed, mesh)) in streaming.meshes.iter().zip(&meshes).enumerate() {
                let moved = before[number].vertices != mesh.vertices
                    || before[number].lods != mesh.lods
                    || before[number].finest != mesh.finest;
                assert!(!moved || changed.contains(&number));
                let Some([vertices, indices]) = &streamed.places else {
                    assert_eq!(mesh.finest, streamed.simplest());
                    assert_eq!(mesh.lods[0].0, 0..3);
                    continue;
                };
                assert_eq!(mesh.vertices, *vertices);
                // The versions are one after the other, and fill the place.
                let own = &mesh.lods[mesh.finest..];
                assert_eq!(own[0].0.start, indices.start);
                assert_eq!(own.last().unwrap().0.end, indices.end);
                assert!(own.windows(2).all(|pair| pair[0].0.end == pair[1].0.start));
                assert!(mesh.lods[..mesh.finest].iter().all(|lod| lod.0 == own[0].0));
                taken[0] += vertices.len();
                taken[1] += indices.len();
                coarser += usize::from(mesh.finest > 0);
            }
            for (pool, taken) in [&streaming.vertices, &streaming.indices].iter().zip(taken) {
                // Each has a place of its own.
                assert!(
                    pool.taken
                        .windows(2)
                        .all(|pair| pair[0].end <= pair[1].start)
                );
                assert_eq!(pool.room(), pool.all.len() as u64 - taken as u64);
            }
            // All are about as exact as the others, except where the gaps are too small.
            let (_, exact) = streaming.goals(&urgent);
            let fits = (streaming.meshes.iter().zip(&meshes).zip(&urgent))
                .filter(|((streamed, mesh), urgent)| {
                    mesh.finest <= streamed.needed(**urgent * exact)
                })
                .count();
            assert!(fits >= 38, "{fits}");
        }
        assert!(coarser > 1000, "{coarser}");
    }

    #[test]
    fn too_little_room_settles_while_the_camera_stands_still() {
        let random = &mut crate::random::Random::new(8);
        for room in 1..8 {
            let (mut streaming, mut meshes) = streaming(60, room);
            for _ in 0..10 {
                let urgent: Vec<_> = (0..60)
                    .map(|_| 200.0f32.powf(random.between(-0.5, 1.0)))
                    .collect();
                let frames = (0..200)
                    .position(|_| streaming.choose(&mut meshes, &urgent, false).1)
                    .expect("it settles");
                let (again, _) = streaming.choose(&mut meshes, &urgent, false);
                assert!(frames < 20 && again.len() <= 2, "{frames}, {}", again.len());
            }
        }
    }

    #[test]
    fn one_mesh_can_become_whole_in_a_pool_of_its_size() {
        let (mut streaming, mut meshes) = streaming(1, 1);
        for urgency in [1.5, 3.0, 1e9] {
            streaming.choose(&mut meshes, &[urgency], true);
            let needed = streaming.meshes[0].needed(urgency);
            assert!(meshes[0].finest <= needed);
        }
        assert_eq!(meshes[0].finest, 0);
    }

    #[test]
    fn the_most_urgent_object_is_found_without_looking_at_all() {
        let random = &mut crate::random::Random::new(5);
        let mut all: Vec<_> = (0..4000)
            .map(|index| {
                let center = Vec3::new(
                    random.between(-3000.0, 3000.0),
                    random.between(0.0, 900.0),
                    random.between(-3000.0, 3000.0),
                );
                let ball = Ball {
                    center,
                    radius: random.between(0.1, 9.0),
                    error: random.between(0.01, 0.3),
                };
                (index % 7, ball)
            })
            .collect();
        let places = Places::new(Vec::new(), all.clone());
        for step in 0..20 {
            let view = View {
                position: Vec3::new(step as f32 * 400.0 - 4000.0, 300.0, 50.0),
                detail: 0.001,
                time: 0.0,
            };
            let mut expected = [0.0f32; 8];
            for (number, ball) in &mut all {
                expected[*number] = expected[*number].max(ball.urgency(view));
            }
            let mut found = [0.0; 8];
            places.find(view, &mut found);
            assert_eq!(found, expected);
        }
    }
}
