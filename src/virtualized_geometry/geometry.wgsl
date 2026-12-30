// Reading the triangles of clusters, and drawing them into the visibility buffer: a number for each
// pixel that says which triangle it shows. From "The Visibility Buffer" (Burns and Hunt, 2013).

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(3) var<storage, read> visible: array<VisibleCluster>;
@group(0) @binding(4) var<storage, read> cluster_data: array<u32>;
// Six numbers for each vertex: its position and direction.
@group(0) @binding(5) var<storage, read> vertices: array<f32>;
@group(0) @binding(6) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(7) var<storage, read> materials: array<Material>;
@group(0) @binding(8) var colors: texture_2d_array<f32>;
@group(0) @binding(9) var values: texture_2d_array<f32>;
@group(0) @binding(10) var image_sampler: sampler;

// The number of a corner of a triangle in `vertices`.
fn vertex_number(cluster: Cluster, triangle: u32, corner: u32) -> u32 {
    let packed = cluster_data[cluster.first + (cluster.counts & 0xffffu) + triangle];
    return cluster_data[cluster.first + ((packed >> (corner * 8u)) & 0xffu)];
}

fn vertex_position(vertex: u32) -> vec3f {
    let at = vertex * 6u;
    return vec3f(vertices[at], vertices[at + 1u], vertices[at + 2u]);
}

fn vertex_normal(vertex: u32) -> vec3f {
    let at = vertex * 6u + 3u;
    return vec3f(vertices[at], vertices[at + 1u], vertices[at + 2u]);
}

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    // The place in `visible` and the triangle, counted from 1.
    @location(0) @interpolate(flat) id: u32,
    @location(1) @interpolate(flat) material: u32,
    @location(2) uv: vec2f,
}

@vertex
fn vs_main(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) slot: u32,
) -> VertexOutput {
    let item = visible[slot];
    let cluster = clusters[item.cluster];
    let triangle = index / 3u;
    var out: VertexOutput;
    // Every cluster is drawn with room for the most triangles. The rest of them have no size.
    if triangle >= cluster.counts >> 16u {
        return out;
    }
    let vertex = vertex_number(cluster, triangle, index % 3u);
    let world = transform_point(objects[item.object].model, vertex_position(vertex));
    out.clip_position = frame.view_projection * vec4f(world, 1.0);
    out.id = slot * TRIANGLES + triangle + 1u;
    out.material = objects[item.object].material;
    out.uv = uvs[vertex];
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) u32 {
    return in.id;
}

@fragment
fn fs_cutout(in: VertexOutput) -> @location(0) u32 {
    let material = materials[in.material];
    let image = max(material.images.x & 0xffffu, 1u) - 1u;
    let alpha = textureSample(colors, image_sampler, in.uv, image).a;
    if alpha < cutoff(material) {
        discard;
    }
    return in.id;
}
