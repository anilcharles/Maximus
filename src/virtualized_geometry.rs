//! Virtualized geometry: draws only as many triangles as can be seen.
//!
//! Every mesh is cut into clusters of up to 128 triangles. Neighbouring clusters are simplified
//! together, again and again, which gives a graph of clusters from exact to coarse. For every
//! picture the graphics card picks clusters from it, each just exact enough for its distance, and
//! draws them into the G-buffer, so that they are lit like everything else. After "A Deep Dive into
//! Nanite Virtualized Geometry" (Karis et al., 2021). Clusters of tiny triangles are drawn by a
//! compute shader on graphics cards with 64-bit atomics: see small.rs. An M1 has none, and there the
//! graphics card's own triangle drawing does all of it.
//!
//! Shadows and path tracing still use the meshes. See `docs/virtualized-geometry.md`.

mod aggregate;
pub mod small;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, UVec2, Vec3, Vec4};
use wgpu::BufferUsages as Usage;

pub use small::SmallTriangles;

use crate::{
    gfx::{self, Readback},
    mesh::{Mesh, Vertex},
    profiler::Profiler,
    scene::Scene,
    scene_data::SceneData,
    visibility,
};

/// The most triangles, and vertices, of a cluster.
const TRIANGLES: usize = 128;
/// Must match `CHUNK` in shared.wgsl.
const CHUNK: usize = 64;
/// The most clusters of one kind that can be drawn at once. A kind is solid, seen from both
/// sides, or with holes.
const MOST_VISIBLE: u32 = 1 << 20;
/// The most chunks of clusters that can be looked at in one frame.
const MOST_CHUNKS: u64 = 1 << 22;
/// The numbers of `Arguments` in shared.wgsl.
const ARGUMENTS: usize = 23;
/// Those before `lost`, which start again when a frame chooses clusters a second time.
const STARTS_AGAIN: usize = 21;
/// The most clusters that can wait to be looked at again, see cull.wgsl.
const MOST_WAITING: u32 = 1 << 19;
/// The most triangles of each kind that there is room for. Plants are mostly of the last kind, and a
/// forest draws about 27 million of theirs.
const MOST_TRIANGLES: [u64; 3] = [8 << 20, 8 << 20, 32 << 20];
/// How much closer an object has to be to be drawn as clusters each time there was no room for some.
const CLOSER: f32 = 2.0;
/// Closer than this, clusters are not worth it, so only whole meshes are drawn then.
const CLOSEST: f32 = 1000.0;

/// Must match `Cluster` in shared.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ClusterData {
    bounds: [f32; 4],
    own_ball: [f32; 4],
    parent_ball: [f32; 4],
    own_error: f32,
    parent_error: f32,
    first: u32,
    counts: u32,
}

#[cfg(test)]
impl ClusterData {
    fn triangles(&self) -> usize {
        (self.counts >> 16) as usize
    }
}

/// Must match `ClusteredMesh` in shared.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshData {
    bounds: [f32; 4],
    first_cluster: u32,
    cluster_count: u32,
    /// Of the mesh itself. Clusters can reach out of it.
    radius: f32,
    simple_error: f32,
}

/// Must match `Params` in shared.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    planes: [Vec4; 6],
    /// Where the list of each kind starts, and in `w` how long each is.
    first: [u32; 4],
    error_per_meter: f32,
    show_clusters: u32,
    first_waiting: u32,
    most_waiting: u32,
    /// See `Params` in shared.wgsl.
    small: f32,
    padding: [u32; 3],
}

/// Must match `ClusterVertex` in corners.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ClusterVertex {
    position: [f32; 3],
    /// See `pack_direction`.
    normal: u32,
    uv: [f32; 2],
}

/// Three numbers from -1 to 1 in 10 bits each, to keep vertices small.
fn pack_direction(direction: [f32; 3]) -> u32 {
    let part = |x: f32| (x.clamp(-1.0, 1.0) * 511.0).round() as i32 as u32 & 0x3ff;
    let [x, y, z] = direction.map(part);
    x | y << 10 | z << 20
}

/// The clusters of one mesh, from exact to coarse.
#[derive(Default)]
struct Clusters {
    clusters: Vec<ClusterData>,
    /// For each cluster the numbers of its vertices, then three corners packed into each triangle.
    data: Vec<u32>,
    /// Vertices that the mesh doesn't have. Their numbers come after those of the mesh.
    vertices: Vec<Vertex>,
    uvs: Vec<[f32; 2]>,
}

fn ball(bounds: &meshopt::ClodBounds) -> [f32; 4] {
    let [x, y, z] = bounds.center;
    [x, y, z, bounds.radius]
}

/// Locks the points that a mesh shares with the meshes beside it: those of sides with one triangle.
fn edge(mesh: &Mesh) -> Vec<meshopt::SimplifyVertex> {
    let mut sides = std::collections::HashMap::new();
    for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            *sides.entry((from.min(to), from.max(to))).or_insert(0) += 1;
        }
    }
    let mut locks = vec![meshopt::SimplifyVertex::None; mesh.vertices.len()];
    for ((from, to), _) in sides.into_iter().filter(|(_, count)| *count == 1) {
        locks[from as usize] = meshopt::SimplifyVertex::Lock;
        locks[to as usize] = meshopt::SimplifyVertex::Lock;
    }
    locks
}

impl Clusters {
    fn new(mesh: &Mesh) -> Self {
        aggregate::build(mesh).unwrap_or_else(|| Self::of_surface(mesh))
    }

    fn of_surface(mesh: &Mesh) -> Self {
        let bytes: &[u8] = bytemuck::cast_slice(&mesh.vertices);
        let vertices = meshopt::VertexDataAdapter::new(bytes, size_of::<Vertex>(), 0)
            .expect("vertices start with their position");
        // The direction, and the place on the images. Zero if it has none.
        let attributes: Vec<[f32; 5]> = (mesh.vertices.iter().enumerate())
            .map(|(index, vertex)| {
                let [x, y, z] = vertex.normal;
                let [u, v] = mesh.uvs.get(index).copied().unwrap_or_default();
                [x, y, z, u, v]
            })
            .collect();
        let edge = mesh.keeps_edge.then(|| edge(mesh));
        let input = meshopt::ClodMesh {
            vertex_lock: edge.as_deref(),
            vertex_attributes: attributes.as_flattened(),
            vertex_attributes_stride: size_of::<[f32; 5]>(),
            attribute_weights: &[0.5, 0.5, 0.5, 0.5, 0.5],
            // Where images have a seam, both sides stay together.
            attribute_protect_mask: 0b11000,
            ..meshopt::ClodMesh::new(&mesh.indices, &vertices)
        };
        let config = meshopt::clod_default_config(TRIANGLES);
        let mut out = Self::default();
        let mut groups: Vec<meshopt::ClodBounds> = Vec::new();
        meshopt::clod_build(config, &input, |group, clusters| {
            for cluster in clusters {
                // The group that this cluster is a simpler version of. The most exact have none.
                let own = usize::try_from(cluster.refined).ok().map(|i| groups[i]);
                let (numbers, corners) = meshopt::clod_local_indices(cluster.indices);
                out.clusters.push(ClusterData {
                    bounds: ball(&cluster.bounds),
                    own_ball: own.as_ref().map_or([0.0; 4], ball),
                    parent_ball: ball(&group.simplified),
                    own_error: own.map_or(0.0, |own| own.error),
                    parent_error: group.simplified.error,
                    first: out.data.len() as u32,
                    counts: numbers.len() as u32 | ((corners.len() / 3) as u32) << 16,
                });
                out.data.extend(numbers);
                let triangles = corners.as_chunks::<3>().0;
                out.data.extend(
                    triangles
                        .iter()
                        .map(|&[a, b, c]| u32::from_le_bytes([a, b, c, 0])),
                );
            }
            groups.push(group.simplified);
            groups.len() as i32 - 1
        });
        out
    }
}

#[cfg(test)]
impl Clusters {
    /// The clusters that together are the whole mesh, no further than `error` from the real one.
    fn cut(&self, error: f32) -> impl Iterator<Item = &ClusterData> {
        let fits = move |c: &&ClusterData| c.own_error <= error && c.parent_error > error;
        self.clusters.iter().filter(fits)
    }

    fn triangles(&self, error: f32) -> usize {
        self.cut(error).map(ClusterData::triangles).sum()
    }
}

/// Uses all cores, because a detailed mesh takes a while.
fn build_all(meshes: &[Arc<Mesh>]) -> Vec<Clusters> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..cores {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(mesh) = meshes.get(index) else {
                        return;
                    };
                    let clusters = Clusters::new(mesh);
                    done.lock()
                        .expect("no thread stopped")
                        .push((index, clusters));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no thread stopped");
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, clusters)| clusters).collect()
}

type Cache = HashMap<usize, (Weak<Mesh>, Arc<Clusters>)>;

/// The clusters of meshes that are still in use. Making them takes a while, so they are kept when
/// a scene is edited.
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
/// The meshes whose clusters are being made.
static BUILDING: LazyLock<Mutex<HashSet<usize>>> = LazyLock::new(Default::default);

fn key(mesh: &Arc<Mesh>) -> usize {
    Arc::as_ptr(mesh) as usize
}

fn known(cache: &Cache, mesh: &Arc<Mesh>) -> Option<Arc<Clusters>> {
    let (source, clusters) = cache.get(&key(mesh))?;
    (source
        .upgrade()
        .is_some_and(|source| Arc::ptr_eq(&source, mesh)))
    .then(|| clusters.clone())
}

fn remember(meshes: &[Arc<Mesh>]) {
    let built = build_all(meshes);
    let mut cache = CACHE.lock().expect("no thread stopped");
    cache.retain(|_, (mesh, _)| mesh.strong_count() > 0);
    for (mesh, clusters) in meshes.iter().zip(built) {
        cache.insert(key(mesh), (Arc::downgrade(mesh), Arc::new(clusters)));
    }
}

/// The clusters of all meshes. If some don't exist yet, `wait` decides whether to make them now,
/// or to make them in the background and give nothing until they are done.
fn clusters_of(meshes: &[Arc<Mesh>], wait: bool) -> Option<Vec<Arc<Clusters>>> {
    let find = || {
        let cache = CACHE.lock().expect("no thread stopped");
        let found: Vec<_> = meshes.iter().map(|mesh| known(&cache, mesh)).collect();
        found
    };
    let found = find();
    let missing = || {
        meshes
            .iter()
            .zip(&found)
            .filter(|(_, found)| found.is_none())
    };
    if missing().next().is_none() {
        return found.into_iter().collect();
    }
    if wait {
        let missing: Vec<_> = missing().map(|(mesh, _)| mesh.clone()).collect();
        remember(&missing);
        return find().into_iter().collect();
    }
    let mut building = BUILDING.lock().expect("no thread stopped");
    // One at a time: while points are dragged, every frame has a new mesh, and only the one that
    // is there when the last build ends is worth making.
    if building.is_empty() {
        let new: Vec<_> = missing().map(|(mesh, _)| mesh.clone()).collect();
        building.extend(new.iter().map(key));
        std::thread::spawn(move || {
            remember(&new);
            let mut building = BUILDING.lock().expect("no thread stopped");
            for mesh in &new {
                building.remove(&key(mesh));
            }
        });
    }
    None
}

/// For each mesh its clusters, or none if it bends.
type ClustersOfAll = Vec<Option<Arc<Clusters>>>;

/// The clusters of all meshes. They only change with the meshes, and there can be a lot of them, so they
/// stay when objects are added or removed.
struct MeshBuffers {
    made_of: ClustersOfAll,
    /// The meshes of the scene that they were made for.
    meshes: Vec<Weak<Mesh>>,
    clusters: wgpu::Buffer,
    numbers: wgpu::Buffer,
    vertices: wgpu::Buffer,
}

/// What depends on what is in the scene.
struct Buffers {
    /// For each of `CULL_BINDINGS`.
    cull: [wgpu::BindGroup; 10],
    draw: [wgpu::BindGroup; 3],
    /// Where the list of each kind of cluster starts, and how long each is.
    first: [u32; 4],
    /// The corners of the chosen triangles, which the clusters are drawn with.
    indices: wgpu::Buffer,
    /// How many indices there is room for, of each kind.
    room: [u64; 3],
    arguments: wgpu::Buffer,
    empty_arguments: wgpu::Buffer,
    /// The arguments of both times that a frame chooses clusters.
    both: wgpu::Buffer,
    most_waiting: u32,
    /// How many groups of `cull_clusters` to run.
    dispatch: wgpu::Buffer,
    small: Option<small::Buffers>,
}

pub struct VirtualizedGeometry {
    /// For each of `CULL_BINDINGS`.
    cull: [wgpu::ComputePipeline; 10],
    /// For clusters seen from the front only, from both sides, and with holes.
    draw: [wgpu::RenderPipeline; 3],
    /// Draws clusters of tiny triangles, if the graphics card can do that.
    small: Option<SmallTriangles>,
    params: wgpu::Buffer,
    mesh_buffers: Option<MeshBuffers>,
    buffers: Option<Buffers>,
    /// The scene's data is too large for this graphics card.
    too_large: bool,
    /// How many times closer than usual an object has to be to be drawn as clusters, so that all of
    /// them fit. The others are drawn whole, which looks the same.
    closeness: f32,
    /// Not even the clusters of the closest objects fit, so whole meshes are drawn.
    gave_up: bool,
    /// The most triangles of each kind that there is room for.
    most: [u64; 3],
    /// Brings back the numbers of `Arguments`, to see whether there was room.
    lost: Readback,
}

/// The bindings of each entry of cull.wgsl.
const CULL_BINDINGS: [(&str, &[u32]); 10] = [
    ("cull_objects", &[0, 1, 2, 3, 4, 5, 9, 12]),
    ("count_chunks", &[4, 5, 8]),
    ("cull_clusters", &[0, 1, 2, 3, 4, 5, 6, 7, 10, 11]),
    ("clamp_draws", &[5, 11]),
    ("cull_seen_objects", &[0, 1, 2, 3, 4, 5, 9, 12]),
    ("cull_seen_clusters", &[0, 1, 2, 3, 4, 5, 6, 7, 10, 11]),
    ("cull_new_objects", &[0, 1, 2, 3, 4, 5, 9, 12]),
    ("cull_new_clusters", &[0, 1, 2, 3, 4, 5, 6, 7, 10, 11]),
    ("count_waiting", &[3, 5, 8]),
    ("cull_waiting_clusters", &[0, 1, 3, 5, 6, 7, 9, 10, 11]),
];

/// How a step finds out how often it runs.
#[derive(Clone, Copy)]
enum Runs {
    Objects,
    Once,
    /// As often as the step before it says.
    Counted,
}

/// What occlusion culling knows, see cull.wgsl.
pub struct Hidden<'a> {
    pub seen: &'a wgpu::Buffer,
    pub pyramid: &'a wgpu::TextureView,
    /// Everything that was seen in the last frame is drawn already.
    pub late: bool,
}

/// The shader that chooses clusters.
fn cull_source() -> String {
    format!(
        "{}{}",
        include_str!("virtualized_geometry/shared.wgsl"),
        include_str!("virtualized_geometry/cull.wgsl")
    )
}

fn are_same(old: &ClustersOfAll, new: &ClustersOfAll) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|pair| match pair {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (old, new) => old.is_none() && new.is_none(),
        })
}

/// Where the clusters of each mesh are in those of all.
fn mesh_list(data: &SceneData, all: &ClustersOfAll) -> Vec<MeshData> {
    let mut first_cluster = 0;
    (data.meshes.iter().zip(all))
        .map(|(mesh, own)| {
            let clusters = own.as_ref().map_or(&[][..], |own| &own.clusters);
            // Pieces that have grown can reach out of the mesh.
            let has_grown = own.as_ref().is_some_and(|own| !own.vertices.is_empty());
            let grown = clusters.iter().filter(|_| has_grown);
            let reach = grown.map(|cluster| {
                let [x, y, z, radius] = cluster.bounds;
                mesh.center.distance(Vec3::new(x, y, z)) + radius
            });
            let [x, y, z] = mesh.center.to_array();
            let data = MeshData {
                bounds: [x, y, z, reach.fold(mesh.radius, f32::max)],
                first_cluster,
                cluster_count: clusters.len() as u32,
                radius: mesh.radius,
                simple_error: mesh.simple_error(),
            };
            first_cluster += data.cluster_count;
            data
        })
        .collect()
}

impl MeshBuffers {
    /// Nothing if one of them would be larger than `largest` bytes.
    fn new(
        device: &wgpu::Device,
        scene: &Scene,
        made_of: ClustersOfAll,
        largest: u64,
    ) -> Option<Self> {
        let (mut clusters, mut numbers, mut vertices) = (Vec::new(), Vec::new(), Vec::new());
        for (own, mesh) in made_of.iter().zip(&scene.meshes) {
            let Some(own) = own else {
                continue;
            };
            let first = numbers.len() as u32;
            clusters.extend(own.clusters.iter().map(|cluster| ClusterData {
                first: cluster.first + first,
                ..*cluster
            }));
            let first_vertex = vertices.len() as u32;
            let mut add = |new: &[Vertex], uvs: &[[f32; 2]]| {
                vertices.extend(new.iter().enumerate().map(|(index, vertex)| ClusterVertex {
                    position: vertex.position,
                    normal: pack_direction(vertex.normal),
                    uv: uvs.get(index).copied().unwrap_or_default(),
                }));
            };
            add(&mesh.vertices, &mesh.uvs);
            add(&own.vertices, &own.uvs);
            // The number of each vertex among those of all meshes.
            numbers.extend_from_slice(&own.data);
            for cluster in &own.clusters {
                let start = (first + cluster.first) as usize;
                for number in &mut numbers[start..start + (cluster.counts & 0xffff) as usize] {
                    *number += first_vertex;
                }
            }
        }
        let sizes = [
            size_of_val(&clusters[..]),
            size_of_val(&numbers[..]),
            size_of_val(&vertices[..]),
        ];
        if sizes.iter().any(|size| *size as u64 > largest) {
            return None;
        }
        Some(Self {
            clusters: gfx::buffer(device, "clusters", &clusters, Usage::STORAGE),
            numbers: gfx::buffer(device, "cluster data", &numbers, Usage::STORAGE),
            vertices: gfx::buffer(device, "cluster vertices", &vertices, Usage::STORAGE),
            made_of,
            meshes: scene.meshes.iter().map(Arc::downgrade).collect(),
        })
    }

    fn belong_to(&self, meshes: &[Arc<Mesh>]) -> bool {
        self.meshes.len() == meshes.len()
            && (self.meshes.iter().zip(meshes))
                .all(|(known, mesh)| std::ptr::eq(known.as_ptr(), Arc::as_ptr(mesh)))
    }
}

impl VirtualizedGeometry {
    /// `draw` are the G-buffer's pipelines with `vs_cluster` of draw.wgsl, and `resolve` the one with
    /// resolve.wgsl, if `SmallTriangles::is_possible`.
    pub fn new(
        device: &wgpu::Device,
        draw: [wgpu::RenderPipeline; 3],
        resolve: Option<wgpu::RenderPipeline>,
    ) -> Self {
        let module = gfx::shader(device, "virtualized culling", &cull_source());
        let cull =
            CULL_BINDINGS.map(|(entry, _)| gfx::compute_pipeline(device, entry, &module, entry));
        let params = gfx::buffer(
            device,
            "cluster params",
            &[Params::zeroed()],
            Usage::UNIFORM | Usage::COPY_DST,
        );
        Self {
            cull,
            draw,
            small: resolve.map(|resolve| SmallTriangles::new(device, resolve)),
            params,
            mesh_buffers: None,
            buffers: None,
            too_large: false,
            closeness: 1.0,
            gave_up: false,
            most: MOST_TRIANGLES,
            lost: Readback::new(device, "lost clusters", 2 * ARGUMENTS as u64 * 4),
        }
    }

    /// The materials' graphs changed, and with them the shaders.
    pub fn replace_pipelines(
        &mut self,
        draw: [wgpu::RenderPipeline; 3],
        resolve: Option<wgpu::RenderPipeline>,
    ) {
        self.draw = draw;
        if let (Some(small), Some(resolve)) = (&mut self.small, resolve) {
            small.resolve = resolve;
        }
        self.buffers = None;
    }

    /// The scene's data has new buffers. The clusters stay if its meshes are the same, and make room
    /// at once if not, also while this is switched off.
    pub fn objects_replaced(&mut self, scene: &Scene) {
        self.buffers = None;
        if (self.mesh_buffers.as_ref()).is_some_and(|known| !known.belong_to(&scene.meshes)) {
            self.mesh_buffers = None;
        }
        self.too_large = false;
        self.gave_up = false;
    }

    /// False if there is no room for this scene.
    pub fn fits(&self) -> bool {
        !self.too_large && !self.gave_up
    }

    /// Finds out whether the last frames had room for all clusters. If not, the next ones
    /// draw more objects whole, because leaving clusters out would leave holes, and fewer again once
    /// there is room for that. Call after submitting a frame.
    pub fn check_room(&mut self) {
        self.lost.submitted();
        if let Some(numbers) = self.lost.take()
            && let Some(buffers) = &self.buffers
        {
            let room = buffers.room;
            self.adjust(&numbers, room);
        }
    }

    fn adjust(&mut self, numbers: &[u32], room: [u64; 3]) {
        let (first, second) = numbers.split_at(ARGUMENTS);
        // It is only counted on from the first to the second time.
        let lost = first[STARTS_AGAIN].max(second[STARTS_AGAIN]);
        let indices = |kind: usize| first[kind * 5].max(second[kind * 5]);
        if lost > 0 && self.closeness * CLOSER > CLOSEST {
            self.gave_up = true;
            log::error!(
                "virtualized geometry: there is no room for this view, so whole meshes are drawn"
            );
        } else if lost > 0 {
            self.closeness *= CLOSER;
            log::info!(
                "virtualized geometry: no room for {lost} clusters, so only objects {} times as \
                 close get them",
                self.closeness
            );
        } else if self.closeness > 1.0
            // With room for all that could be added, and some to spare.
            && (0..3).all(|kind| {
                (f64::from(indices(kind)) * f64::from(CLOSER).powi(2) * 1.2) <= room[kind] as f64
            })
        {
            self.closeness = (self.closeness / CLOSER).max(1.0);
        }
    }

    /// Makes what is needed to draw. False if the clusters aren't there yet.
    pub fn is_ready(
        &mut self,
        device: &wgpu::Device,
        scene: &Scene,
        data: &SceneData,
        frame_buffer: &wgpu::Buffer,
        wait: bool,
    ) -> bool {
        if self.buffers.is_none() && !self.too_large {
            // What bends has none, and is drawn as a whole.
            let pairs = scene.meshes.iter().zip(&data.meshes);
            let stiff = pairs.filter(|(_, range)| !range.is_posed);
            let stiff: Vec<_> = stiff.map(|(mesh, _)| mesh.clone()).collect();
            let Some(clusters) = clusters_of(&stiff, wait) else {
                return false;
            };
            let mut clusters = clusters.into_iter();
            let each = (data.meshes.iter())
                .map(|range| (!range.is_posed).then(|| clusters.next().expect("one for each")));
            let clusters = each.collect();
            self.buffers = self.create_buffers(device, scene, data, frame_buffer, clusters);
            self.too_large = self.buffers.is_none();
            if self.too_large {
                log::error!("virtualized geometry: the scene is too large for this graphics card");
            }
        }
        self.buffers.is_some() && !self.gave_up
    }

    /// True while clusters are made in the background.
    pub fn is_making(&self) -> bool {
        self.buffers.is_none() && !self.too_large
    }

    fn create_buffers(
        &mut self,
        device: &wgpu::Device,
        scene: &Scene,
        data: &SceneData,
        frame_buffer: &wgpu::Buffer,
        all: ClustersOfAll,
    ) -> Option<Buffers> {
        let meshes = mesh_list(data, &all);
        // 0 if seen from the front only, 1 from both sides, and 2 with holes, for each batch.
        let kinds: Vec<u32> = (data.batches.iter())
            .map(|batch| match (batch.cutout, batch.two_sided) {
                (true, _) => 2,
                (false, two_sided) => u32::from(two_sided),
            })
            .collect();
        let mut most = [0u64; 3];
        let mut chunk_count = 0;
        // With all detail, which is the most that can be drawn.
        let mut most_triangles = [0u64; 3];
        for (batch, kind) in data.batches.iter().zip(&kinds) {
            let count = u64::from(meshes[batch.mesh].cluster_count);
            most[*kind as usize] += count * batch.objects.len() as u64;
            chunk_count += count.div_ceil(CHUNK as u64) * batch.objects.len() as u64;
            let full = scene.meshes[batch.mesh].indices.len() as u64 / 3;
            most_triangles[*kind as usize] += full * batch.objects.len() as u64;
        }
        let length = most
            .into_iter()
            .max()
            .unwrap_or(0)
            .clamp(1, u64::from(MOST_VISIBLE)) as u32;
        let first = [0, length, 2 * length, length];

        let largest = device.limits().max_storage_buffer_binding_size;
        // Each kind has a part of the indices for itself. Clusters of pieces that have grown
        // can have a few more triangles than the mesh, so there is some room to spare.
        let mut room: [u64; 3] = std::array::from_fn(|kind| {
            let most = most_triangles[kind];
            (most + most / 8 + 128).min(self.most[kind])
        });
        let wanted: u64 = room.iter().sum::<u64>() * 12;
        if wanted > largest {
            room = room
                .map(|room| (u128::from(room) * u128::from(largest) / u128::from(wanted)) as u64);
        }
        // Dropped before the new ones are made, so that there is never twice as much.
        let known = (self.mesh_buffers.take()).filter(|known| are_same(&known.made_of, &all));
        let mesh_buffers = match known {
            Some(known) => known,
            None => MeshBuffers::new(device, scene, all, largest)?,
        };
        let MeshBuffers {
            clusters,
            numbers,
            vertices,
            ..
        } = self.mesh_buffers.insert(mesh_buffers);
        let indices = gfx::empty_buffer(
            device,
            "cluster indices",
            room.iter().sum::<u64>() * 12,
            Usage::STORAGE | Usage::INDEX,
        );
        let size = chunk_count.clamp(1, MOST_CHUNKS) * 12;
        let chunks = gfx::empty_buffer(device, "chunks", size, Usage::STORAGE);
        let most_waiting = most.iter().sum::<u64>().clamp(1, u64::from(MOST_WAITING)) as u32;
        // Three lists for each kind, one for small.wgsl, and then those that wait.
        let size = (u64::from(length) * 4 + u64::from(most_waiting)) * 8;
        let visible = gfx::empty_buffer(device, "visible clusters", size, Usage::STORAGE);
        let meshes = gfx::buffer(device, "clustered meshes", &meshes, Usage::STORAGE);
        let kinds = gfx::buffer(device, "batch kinds", &kinds, Usage::STORAGE);
        let mut empty_arguments = [0; ARGUMENTS];
        let mut first_index = 0;
        let draws = empty_arguments[..15].as_chunks_mut::<5>().0;
        for (draw, room) in draws.iter_mut().zip(room) {
            // No indices yet, of one instance, after those of the kinds before.
            *draw = [0, 1, first_index, 0, 0];
            first_index += room as u32 * 3;
        }
        // Where the indices of the last kind end.
        let end = first_index;
        let arguments = gfx::buffer(
            device,
            "cluster arguments",
            &empty_arguments,
            Usage::STORAGE | Usage::INDIRECT | Usage::COPY_DST | Usage::COPY_SRC,
        );
        let empty_arguments = gfx::buffer(
            device,
            "no cluster arguments",
            &empty_arguments,
            Usage::COPY_SRC,
        );
        let both = gfx::buffer(
            device,
            "both cluster arguments",
            &[[0u32; ARGUMENTS]; 2],
            Usage::COPY_SRC | Usage::COPY_DST,
        );
        let dispatch = gfx::buffer(
            device,
            "cluster dispatch",
            &[[0u32; 4]],
            Usage::STORAGE | Usage::INDIRECT,
        );
        let cull_resources = [
            (0, frame_buffer.as_entire_binding()),
            (1, data.objects.as_entire_binding()),
            (2, meshes.as_entire_binding()),
            (3, self.params.as_entire_binding()),
            (4, chunks.as_entire_binding()),
            (5, arguments.as_entire_binding()),
            (6, clusters.as_entire_binding()),
            (7, visible.as_entire_binding()),
            (8, dispatch.as_entire_binding()),
            (9, kinds.as_entire_binding()),
            (10, numbers.as_entire_binding()),
            (11, indices.as_entire_binding()),
            (12, data.stand_ins.as_entire_binding()),
        ];
        let cull = std::array::from_fn(|entry| {
            let used: Vec<_> = (cull_resources.iter())
                .filter(|(binding, _)| CULL_BINDINGS[entry].1.contains(binding))
                .cloned()
                .collect();
            gfx::bind(device, &self.cull[entry].get_bind_group_layout(0), &used)
        });
        let draw = self.draw.each_ref().map(|pipeline| {
            let mut resources = vec![
                (0, frame_buffer.as_entire_binding()),
                (1, data.objects.as_entire_binding()),
                (2, data.materials.as_entire_binding()),
                (8, data.parameters.as_entire_binding()),
                (9, clusters.as_entire_binding()),
                (10, visible.as_entire_binding()),
                (11, numbers.as_entire_binding()),
                (12, vertices.as_entire_binding()),
                (13, self.params.as_entire_binding()),
            ];
            resources.extend(data.image_bindings([5, 6, 7]));
            if data.tracks.is_made() {
                resources.push((40, data.tracks.buffer.as_entire_binding()));
            }
            gfx::bind(device, &pipeline.get_bind_group_layout(0), &resources)
        });
        let small = self.small.as_ref().map(|small| {
            let parts = [
                (0, frame_buffer),
                (1, &data.objects),
                (2, &data.materials),
                (5, &arguments),
                (7, &kinds),
                (8, &data.parameters),
                (9, clusters),
                (10, &visible),
                (11, numbers),
                (12, vertices),
                (13, &self.params),
            ];
            let mut parts: Vec<_> = parts.map(|(number, part)| (number, part.clone())).into();
            if data.tracks.is_made() {
                parts.push((40, data.tracks.buffer.clone()));
            }
            small.bind(device, parts)
        });
        debug_assert!(u64::from(end) * 4 <= indices.size());
        Some(Buffers {
            cull,
            draw,
            first,
            indices,
            room: room.map(|triangles| triangles * 3),
            arguments,
            empty_arguments,
            both,
            most_waiting,
            dispatch,
            small,
        })
    }

    /// Makes room for a picture of this size. Has to be called before `cull`.
    pub fn fit(&mut self, device: &wgpu::Device, data: &SceneData, size: UVec2) {
        if let (Some(small), Some(buffers)) = (&self.small, &mut self.buffers)
            && let Some(own) = &mut buffers.small
        {
            small.fit(device, data, own, size);
        }
    }

    /// Chooses the clusters of a frame. With `hidden`, call it twice, and draw after each.
    pub fn cull(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
        choice: &Choice,
        hidden: Option<Hidden>,
    ) {
        let Some(buffers) = &self.buffers else {
            return;
        };
        let params = Params {
            planes: if choice.culling {
                visibility::planes(choice.view_projection)
            } else {
                [Vec4::W; 6]
            },
            first: buffers.first,
            error_per_meter: choice.error_per_meter,
            show_clusters: u32::from(choice.show_clusters),
            first_waiting: buffers.first[3] * 4,
            most_waiting: buffers.most_waiting,
            small: match (&self.small, &buffers.small) {
                (Some(small), Some(buffers)) => small.size(buffers),
                _ => 0.0,
            },
            padding: [0; 3],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let late = hidden.as_ref().is_some_and(|hidden| hidden.late);
        // What is lost and what waits is counted for the whole frame.
        let again = if late { STARTS_AGAIN } else { ARGUMENTS } as u64 * 4;
        let (empty, arguments) = (&buffers.empty_arguments, &buffers.arguments);
        encoder.copy_buffer_to_buffer(empty, 0, arguments, 0, again);
        let steps: &[(usize, Runs)] = match (&hidden, late) {
            (None, _) => &[
                (0, Runs::Objects),
                (1, Runs::Once),
                (2, Runs::Counted),
                (3, Runs::Once),
            ],
            (_, false) => &[
                (4, Runs::Objects),
                (1, Runs::Once),
                (5, Runs::Counted),
                (3, Runs::Once),
            ],
            (_, true) => &[
                (6, Runs::Objects),
                (1, Runs::Once),
                (7, Runs::Counted),
                (8, Runs::Once),
                (9, Runs::Counted),
                (3, Runs::Once),
            ],
        };
        let name = if late {
            "cull clusters late"
        } else {
            "cull clusters"
        };
        let mut pass = gfx::compute_pass(encoder, profiler, name);
        for (step, runs) in steps {
            let pipeline = &self.cull[*step];
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &buffers.cull[*step], &[]);
            if let Some(hidden) = &hidden {
                let resource = match step {
                    4 | 6 => Some((0, hidden.seen.as_entire_binding())),
                    5 | 7 | 9 => Some((1, gfx::view(hidden.pyramid))),
                    _ => None,
                };
                if let Some(resource) = resource {
                    let layout = pipeline.get_bind_group_layout(1);
                    pass.set_bind_group(1, &gfx::bind(device, &layout, &[resource]), &[]);
                }
            }
            match runs {
                Runs::Objects => pass.dispatch_workgroups(choice.object_count.div_ceil(64), 1, 1),
                Runs::Once => pass.dispatch_workgroups(1, 1, 1),
                Runs::Counted => pass.dispatch_workgroups_indirect(&buffers.dispatch, 0),
            }
        }
        drop(pass);
        if let (Some(small), Some(buffers)) = (&self.small, &buffers.small) {
            small.draw(encoder, profiler, buffers);
        }
        let size = ARGUMENTS as u64 * 4;
        let place = if late { size } else { 0 };
        encoder.copy_buffer_to_buffer(arguments, 0, &buffers.both, place, size);
        if hidden.is_none() {
            encoder.copy_buffer_to_buffer(empty, 0, &buffers.both, size, size);
        }
        // Only at the end of a frame.
        if (late || hidden.is_none()) && self.lost.is_free() {
            self.lost.copy(encoder, &buffers.both);
        }
    }

    /// Draws the chosen clusters into the G-buffer.
    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        let Some(buffers) = &self.buffers else {
            return;
        };
        pass.set_index_buffer(buffers.indices.slice(..), wgpu::IndexFormat::Uint32);
        for (kind, (pipeline, bindings)) in self.draw.iter().zip(&buffers.draw).enumerate() {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            pass.draw_indexed_indirect(&buffers.arguments, kind as u64 * 20);
        }
        if let (Some(small), Some(buffers)) = (&self.small, &buffers.small) {
            small.resolve(pass, buffers);
        }
    }

    /// See `is_drawn_whole` in common.wgsl. `error_per_meter` is that of whole meshes.
    pub fn error_of_whole(&self, error_per_meter: f32) -> f32 {
        match self.closeness > 1.0 {
            true => error_per_meter.max(1e-4) * self.closeness,
            // Without "lod" it is 0. Then only what has few triangles anyway is drawn whole.
            false => error_per_meter.max(1e-30),
        }
    }

    /// Makes room for fewer triangles of each kind.
    #[cfg(test)]
    pub fn limit(&mut self, triangles: u64) {
        self.most = [triangles; 3];
        self.buffers = None;
        (self.too_large, self.gave_up) = (false, false);
    }

    #[cfg(test)]
    fn numbers(&self, gpu: &crate::gpu::Gpu) -> Vec<u32> {
        let buffers = self.buffers.as_ref().expect("drawn");
        gfx::read_numbers(gpu, &buffers.both)
    }

    /// The clusters that the last frame drew with small.wgsl.
    #[cfg(test)]
    pub fn small(&self, gpu: &crate::gpu::Gpu) -> u32 {
        let numbers = self.numbers(gpu);
        numbers.chunks(ARGUMENTS).map(|numbers| numbers[20]).sum()
    }

    /// The clusters and triangles that the last frame drew.
    #[cfg(test)]
    pub fn counts(&self, gpu: &crate::gpu::Gpu) -> (u32, u32) {
        let mut counts = (0, 0);
        for numbers in self.numbers(gpu).chunks(ARGUMENTS) {
            assert_eq!(numbers[STARTS_AGAIN], 0, "no room for some clusters");
            counts.0 += numbers[15..18].iter().sum::<u32>() + numbers[20];
            counts.1 += numbers[19];
        }
        counts
    }

    /// Draws clusters smaller than this many pixels with the compute shader. False if it can't.
    #[cfg(test)]
    pub fn draw_small(&mut self, size: f32) -> bool {
        (self.small.as_mut()).is_some_and(|small| {
            small.size = size;
            true
        })
    }
}

/// What decides which clusters a frame draws.
pub struct Choice {
    pub object_count: u32,
    pub view_projection: Mat4,
    /// Leaves out what is out of view.
    pub culling: bool,
    /// How far a surface may be from the real one, for each meter from the camera.
    pub error_per_meter: f32,
    pub show_clusters: bool,
}

pub use small::resolve_source;

/// The G-buffer's shader with the vertices of clusters. `gbuffer` is gbuffer.wgsl.
pub fn draw_source(gbuffer: &str) -> String {
    format!(
        "{gbuffer}{}{}{}",
        include_str!("virtualized_geometry/shared.wgsl"),
        include_str!("virtualized_geometry/corners.wgsl"),
        include_str!("virtualized_geometry/draw.wgsl")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gfx, mesh};

    #[test]
    fn every_shader_can_be_read() {
        let draw = draw_source(include_str!("shaders/gbuffer.wgsl"));
        for source in [cull_source(), draw, small::source()] {
            let source = gfx::full_source("", &source);
            // The graphs of materials add code of their own, which is tested with them.
            if !source.contains("run_graph(")
                && let Err(error) = wgpu::naga::front::wgsl::parse_str(&source)
            {
                panic!("{}", error.emit_to_string(&source));
            }
        }
    }

    /// Every edge of a closed mesh has a triangle on both sides. A crack would leave it with one.
    #[test]
    fn a_mix_of_exact_and_coarse_clusters_has_no_cracks() {
        let mesh = mesh::sphere(96);
        let clusters = Clusters::new(&mesh);
        assert_eq!(clusters.triangles(0.0), mesh.indices.len() / 3);
        // Coarser towards one side, as for a camera on the other.
        let coarse = |ball: [f32; 4], error: f32, slope: f32| {
            let distance = (ball[0] + 1.5 - ball[3]).max(0.01);
            error > slope * distance
        };
        for slope in [0.0002, 0.001, 0.004, 0.02] {
            let mut edges: HashMap<[[u32; 3]; 2], i32> = HashMap::new();
            let mut triangles = 0;
            for cluster in &clusters.clusters {
                if coarse(cluster.own_ball, cluster.own_error, slope)
                    || !coarse(cluster.parent_ball, cluster.parent_error, slope)
                {
                    continue;
                }
                let first = cluster.first as usize;
                let count = (cluster.counts & 0xffff) as usize;
                let numbers = &clusters.data[first..first + count];
                let packed = &clusters.data[first + count..][..cluster.triangles()];
                triangles += packed.len();
                for triangle in packed {
                    let [a, b, c, _] = triangle.to_le_bytes().map(|corner| {
                        let number = numbers.get(corner as usize).copied().unwrap_or(0);
                        // The same place can have several vertices, along the seam of the sphere.
                        mesh.vertices[number as usize]
                            .position
                            .map(|x| (x + 0.0).to_bits())
                    });
                    for (from, to) in [(a, b), (b, c), (c, a)] {
                        // The triangles at the poles have no size.
                        if from < to {
                            *edges.entry([from, to]).or_default() += 1;
                        } else if to < from {
                            *edges.entry([to, from]).or_default() -= 1;
                        }
                    }
                }
            }
            assert!(
                triangles > 0 && triangles < mesh.indices.len() / 3,
                "{triangles}"
            );
            assert!(edges.values().all(|sum| *sum == 0), "cracks at {slope}");
        }
    }
}
