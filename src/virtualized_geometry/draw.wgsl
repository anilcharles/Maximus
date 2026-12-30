// The corners of clusters, for the G-buffer. Comes after gbuffer.wgsl and shared.wgsl.

// Must match `ClusterVertex` in virtualized_geometry.rs.
struct ClusterVertex {
    x: f32,
    y: f32,
    z: f32,
    // Three numbers from -1 to 1 in 10 bits each.
    normal: u32,
    u: f32,
    v: f32,
}

fn unpack_direction(packed: u32) -> vec3f {
    let signed = vec3i(
        extractBits(bitcast<i32>(packed), 0u, 10u),
        extractBits(bitcast<i32>(packed), 10u, 10u),
        extractBits(bitcast<i32>(packed), 20u, 10u));
    return vec3f(signed) / 511.0;
}

@group(0) @binding(9) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(10) var<storage, read> visible_clusters: array<VisibleCluster>;
@group(0) @binding(11) var<storage, read> cluster_data: array<u32>;
@group(0) @binding(12) var<storage, read> cluster_vertices: array<ClusterVertex>;
@group(0) @binding(13) var<uniform> params: Params;

@vertex
fn vs_cluster(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) slot: u32,
) -> VertexOutput {
    let item = visible_clusters[slot];
    let cluster = clusters[item.cluster];
    let triangle = index / 3u;
    var out: VertexOutput;
    // Every cluster is drawn with room for the most triangles. The rest of them have no size.
    if triangle >= cluster.counts >> 16u {
        return out;
    }
    let packed = cluster_data[cluster.first + (cluster.counts & 0xffffu) + triangle];
    let corner = (packed >> ((index % 3u) * 8u)) & 0xffu;
    let vertex = cluster_vertices[cluster_data[cluster.first + corner]];
    let object = &objects[item.object];
    let position = vec3f(vertex.x, vertex.y, vertex.z);
    let normal = unpack_direction(vertex.normal);
    let world = transform_point((*object).model, position);
    let clip = frame.view_projection * vec4f(world, 1.0);
    let previous_world = transform_point((*object).previous_model, position);
    let previous = frame.previous_view_projection * vec4f(previous_world, 1.0);
    out.clip_position = clip;
    out.normal = transform_normal((*object).model, normal);
    out.material = (*object).material;
    out.now = clip.xyw;
    out.before = previous.xyw;
    out.uv = image_place(*object, vec2f(vertex.u, vertex.v), position, normal);
    out.tint = select(0u, item.cluster + 1u, params.show_clusters != 0u);
    return out;
}
