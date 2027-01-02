// The clusters of virtualized geometry, for the shaders that choose and draw them.

// How many clusters are looked at together. Must match `CHUNK` in virtualized_geometry.rs.
const CHUNK = 64u;
// The most groups of chunks in one row of a dispatch.
const ROW = 32768u;

// Must match `ClusterData` in virtualized_geometry.rs. Balls have their radius in w.
struct Cluster {
    bounds: vec4f,
    // Where the error of this cluster was measured, and that of the simpler ones made from it.
    own_ball: vec4f,
    parent_ball: vec4f,
    own_error: f32,
    parent_error: f32,
    // Where its vertices are in `cluster_data`. Its triangles come after them.
    first: u32,
    // The number of vertices, and in the upper half the number of triangles.
    counts: u32,
}

// Must match `MeshData` in virtualized_geometry.rs.
struct ClusteredMesh {
    bounds: vec4f,
    first_cluster: u32,
    cluster_count: u32,
    // Of the mesh itself. Clusters can reach out of it.
    radius: f32,
    // For `is_drawn_whole`.
    simple_error: f32,
}

// Must match `Params` in virtualized_geometry.rs.
struct Params {
    planes: array<vec4f, 6>,
    // Where the list of each kind of cluster starts, and in `w` how long each is. Those for small.wgsl
    // come after the third.
    first: vec4u,
    // The largest error that can't be seen, for each meter from the camera.
    error_per_meter: f32,
    // 1 to show each cluster in a color of its own.
    show_clusters: u32,
    // Where the clusters that wait are in the list of chosen ones, and how many there is room for.
    first_waiting: u32,
    most_waiting: u32,
    // Clusters that are smaller than this many pixels are drawn by small.wgsl. 0 for none.
    small: f32,
}

struct Chunk {
    object: u32,
    first_cluster: u32,
    // 0 if seen from the front only, 1 from both sides, and 2 with holes.
    kind: u32,
}

struct VisibleCluster {
    object: u32,
    cluster: u32,
}

// An indirect draw with indices.
struct Draw {
    index_count: atomic<u32>,
    instance_count: u32,
    first_index: u32,
    base_vertex: u32,
    first_instance: u32,
}

// Must match `ARGUMENTS` in virtualized_geometry.rs.
struct Arguments {
    draws: array<Draw, 3>,
    // How many places of each kind in the list of chosen clusters are taken.
    clusters: array<atomic<u32>, 3>,
    chunk_count: atomic<u32>,
    triangles: atomic<u32>,
    // How many clusters were asked to be drawn by small.wgsl.
    small: atomic<u32>,
    // Clusters that there was no room for, or about how many.
    lost: atomic<u32>,
    // Clusters that were hidden in the last frame, and are looked at again.
    waiting: atomic<u32>,
}
