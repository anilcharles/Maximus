// The clusters of virtualized geometry, for the shaders that choose and draw them.

// How many clusters are looked at together. Must match `CHUNK` in virtualized_geometry.rs.
const CHUNK = 64u;
// The most groups of chunks in one row of a dispatch.
const ROW = 32768u;
// The most triangles in a cluster. Must match `TRIANGLES` in virtualized_geometry.rs.
const TRIANGLES = 128u;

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
    padding: vec2u,
}

// Must match `Params` in virtualized_geometry.rs.
struct Params {
    planes: array<vec4f, 6>,
    // Where the list of each kind of cluster starts, and in `w` how long each is.
    first: vec4u,
    // The largest error that can't be seen, for each meter from the camera.
    error_per_meter: f32,
    // 1 to show each cluster in a color of its own.
    show_clusters: u32,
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
    // How many clusters of each kind are drawn.
    clusters: array<atomic<u32>, 3>,
    chunk_count: atomic<u32>,
    triangles: atomic<u32>,
    // Clusters that there was no room for, or about how many.
    lost: atomic<u32>,
}
