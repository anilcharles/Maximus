// The corners of clusters, for the G-buffer. Comes after gbuffer.wgsl, shared.wgsl and corners.wgsl.

@group(0) @binding(9) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(10) var<storage, read> visible_clusters: array<VisibleCluster>;
@group(0) @binding(11) var<storage, read> cluster_data: array<u32>;
@group(0) @binding(12) var<storage, read> cluster_vertices: array<ClusterVertex>;
@group(0) @binding(13) var<uniform> params: Params;

@vertex
fn vs_cluster(@builtin(vertex_index) index: u32) -> VertexOutput {
    // See `indices` in cull.wgsl.
    return corner_of(visible_clusters[index >> 8u], index & 0xffu);
}

fn corner_of(item: VisibleCluster, number: u32) -> VertexOutput {
    let cluster = clusters[item.cluster];
    let vertex = cluster_vertices[cluster_data[cluster.first + number]];
    var out: VertexOutput;
    let object = &objects[item.object];
    let position = vec3f(vertex.x, vertex.y, vertex.z);
    let normal = unpack_direction(vertex.normal);
    let still = transform_point((*object).model, position);
    let world = swayed(*object, (*object).model, still, frame.jitter.z);
    let clip = frame.view_projection * vec4f(world, 1.0);
    let previous_still = transform_point((*object).previous_model, position);
    let previous_world = swayed(*object, (*object).previous_model, previous_still, frame.wind.z);
    let previous = frame.previous_view_projection * vec4f(previous_world, 1.0);
    out.clip_position = clip;
    out.normal = transform_normal((*object).model, normal);
    out.material = (*object).material;
    out.object = item.object;
    out.now = clip.xyw;
    out.before = previous.xyw;
    out.uv = image_place(*object, vec2f(vertex.u, vertex.v), position, normal);
    out.tint = select(0u, item.cluster + 1u, params.show_clusters != 0u);
    return out;
}
