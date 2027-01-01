//! The meshes on the graphics card, and which of them are whole.
//!
//! In a large world most meshes are far away, and only their simplest versions are drawn. With
//! streaming, those stay on the graphics card for all meshes, so that a distant tower is always
//! there. The detailed ones share a pool, and only come once the camera is so close that it could
//! tell the difference.

use std::{collections::HashMap, ops::Range, sync::Arc};

use glam::Vec3;
use wgpu::BufferUsages as Usage;

use crate::{
    mesh::{Mesh, Vertex},
    scene::{Object, Scene},
    scene_data::MeshRange,
};

/// The most memory for whole meshes, in bytes.
const POOL: u64 = if cfg!(test) { 8 << 20 } else { 256 << 20 };
/// Smaller meshes are always whole, in bytes.
const SMALL: u64 = 32 << 10;
/// How much is sent in each frame, in bytes. A single mesh can be more.
const EACH_FRAME: u64 = 8 << 20;
/// A mesh only has to go for one that is this many times more urgent, or the two could take turns.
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
    /// What it is when it isn't whole.
    simple: Range<u32>,
    simple_vertices: Range<u32>,
    /// Its places in the pool, if it is whole.
    places: Option<[Range<u32>; 2]>,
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

    fn room(&self) -> u64 {
        let taken: usize = self.taken.iter().map(ExactSizeIterator::len).sum();
        self.all.len() as u64 - taken as u64
    }

    fn give_back(&mut self, part: &Range<u32>) {
        self.taken.retain(|taken| taken != part);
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

/// The places on the images, one for each vertex.
fn uvs(mesh: &Mesh) -> Vec<[f32; 2]> {
    let mut uvs = mesh.uvs.clone();
    uvs.resize(mesh.vertices.len(), [0.0; 2]);
    uvs
}

impl Geometry {
    /// With `streams`, large meshes start as their simplest version.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, streams: bool) -> Self {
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
            if let Some(simplest) = simplest {
                let all = uvs(mesh);
                let mut known = vec![u32::MAX; mesh.vertices.len()];
                let mut own = Vec::with_capacity(simplest.indices.len());
                for &index in &simplest.indices {
                    let place = &mut known[index as usize];
                    if *place == u32::MAX {
                        *place = vertices.len() as u32 - first_vertex;
                        vertices.push(mesh.vertices[index as usize]);
                        places.push(all[index as usize]);
                    }
                    own.push(*place);
                }
                let range = add(&own);
                let errors = std::iter::once(0.0).chain(mesh.lods.iter().map(|lod| lod.error));
                lods.extend(errors.map(|error| (range.clone(), error)));
                numbers.push(Some(streamed.len()));
                streamed.push(Streamed {
                    mesh: number,
                    simple: range,
                    simple_vertices: first_vertex..vertices.len() as u32,
                    places: None,
                });
            } else {
                vertices.extend_from_slice(&mesh.vertices);
                places.extend(uvs(mesh));
                lods.push((add(&mesh.indices), 0.0));
                lods.extend(mesh.lods.iter().map(|lod| (add(&lod.indices), lod.error)));
                numbers.push(None);
            }
            let (center, radius) = reach.unwrap_or_else(|| mesh.bounds());
            let own_vertices = first_vertex..vertices.len() as u32;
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
                is_whole: simplest.is_none(),
                is_posed: reach.is_some(),
                pose: 0,
            });
        }

        // The pool is as large as all meshes that come and go, or as the limit if they are more.
        let sizes = streamed
            .iter()
            .map(|mesh| lengths(&scene.meshes[mesh.mesh]));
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

    /// Whether a mesh with these lengths would fit if all of these were gone, gaps aside.
    fn could_fit(&self, size: [u64; 2], gone: impl Iterator<Item = usize>) -> bool {
        let mut room = [&self.vertices, &self.indices].map(Pool::room);
        for places in gone.filter_map(|number| self.meshes[number].places.as_ref()) {
            for (room, place) in room.iter_mut().zip(places) {
                *room += place.len() as u64;
            }
        }
        room[0] >= size[0] && room[1] >= size[1]
    }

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
        let mut order: Vec<_> = (0..self.meshes.len()).collect();
        order.sort_by(|a, b| urgent[*b].total_cmp(&urgent[*a]));
        // The ones that can go first are at the end.
        let mut can_go: Vec<_> = (order.iter().copied())
            .filter(|number| self.meshes[*number].places.is_some())
            .collect();
        let mut changed = Vec::new();
        let mut sent = 0;
        self.settled = Some(view);
        let missing = (order.iter().copied())
            .take_while(|number| urgent[*number] > 1.0)
            .filter(|number| self.meshes[*number].places.is_none())
            .collect::<Vec<_>>();
        for number in missing {
            let source = &scene.meshes[self.meshes[number].mesh];
            let size = lengths(source);
            if !all && sent > 0 && sent + bytes(size) > EACH_FRAME {
                self.settled = None;
                break;
            }
            let less_urgent = |gone: &usize| urgent[*gone] * MORE_URGENT < urgent[number];
            if !self.could_fit(size, can_go.iter().copied().filter(less_urgent)) {
                continue;
            }
            let places = loop {
                let places = [&mut self.vertices, &mut self.indices];
                let [vertices, indices] = places;
                let found = vertices.take(size[0] as u32);
                if let Some(vertices) = &found
                    && let Some(indices) = indices.take(size[1] as u32)
                {
                    break Some([vertices.clone(), indices]);
                }
                if let Some(found) = found {
                    vertices.give_back(&found);
                }
                let Some(gone) = can_go.pop_if(|gone| less_urgent(gone)) else {
                    break None;
                };
                self.unload(gone, meshes);
                changed.push(self.meshes[gone].mesh);
            };
            // The gaps are too small for it, but maybe not for another.
            let Some([vertices, indices]) = places else {
                continue;
            };
            sent += bytes(size);
            load(queue, buffers, source, [&vertices, &indices]);
            let streamed = &mut self.meshes[number];
            let mesh = &mut meshes[streamed.mesh];
            let mut first = indices.start;
            let lengths = std::iter::once(source.indices.len())
                .chain(source.lods.iter().map(|lod| lod.indices.len()));
            for ((range, _), length) in mesh.lods.iter_mut().zip(lengths) {
                *range = first..first + length as u32;
                first = range.end;
            }
            mesh.vertices = vertices.clone();
            mesh.is_whole = true;
            changed.push(streamed.mesh);
            streamed.places = Some([vertices, indices]);
        }
        changed.sort_unstable();
        changed.dedup();
        changed
    }

    fn unload(&mut self, number: usize, meshes: &mut [MeshRange]) {
        let streamed = &mut self.meshes[number];
        if let Some([vertices, indices]) = streamed.places.take() {
            self.vertices.give_back(&vertices);
            self.indices.give_back(&indices);
        }
        let mesh = &mut meshes[streamed.mesh];
        for (range, _) in &mut mesh.lods {
            *range = streamed.simple.clone();
        }
        mesh.vertices = streamed.simple_vertices.clone();
        mesh.is_whole = false;
    }
}

/// Sends a whole mesh to its places.
fn load(
    queue: &wgpu::Queue,
    [vertex_buffer, uv_buffer, index_buffer]: [&wgpu::Buffer; 3],
    mesh: &Arc<Mesh>,
    [vertices, indices]: [&Range<u32>; 2],
) {
    let first = u64::from(vertices.start);
    let at = first * size_of::<Vertex>() as u64;
    queue.write_buffer(vertex_buffer, at, bytemuck::cast_slice(&mesh.vertices));
    queue.write_buffer(uv_buffer, first * 8, bytemuck::cast_slice(&uvs(mesh)));
    let mut at = u64::from(indices.start) * 4;
    for part in std::iter::once(&mesh.indices).chain(mesh.lods.iter().map(|lod| &lod.indices)) {
        queue.write_buffer(index_buffer, at, bytemuck::cast_slice(part));
        at += part.len() as u64 * 4;
    }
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
