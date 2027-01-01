// Draws clusters of tiny triangles in a compute shader. A graphics card shades at least four pixels
// for each triangle, which wastes most of its work on those that cover one. Comes after shared.wgsl
// and corners.wgsl.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(5) var<storage, read> numbers: array<u32>;
@group(0) @binding(6) var<storage, read_write> dispatch: vec3u;
@group(0) @binding(7) var<storage, read> kinds: array<u32>;
@group(0) @binding(9) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(10) var<storage, read> visible_clusters: array<VisibleCluster>;
@group(0) @binding(11) var<storage, read> cluster_data: array<u32>;
@group(0) @binding(12) var<storage, read> cluster_vertices: array<ClusterVertex>;
@group(0) @binding(13) var<uniform> params: Params;
// What is seen in each pixel. The upper half is its depth, and the lower half the place in
// `visible_clusters` times 128, plus the number of the triangle, plus 1. So the largest is in front.
@group(0) @binding(14) var<storage, read_write> pixels: array<atomic<u64>>;

// How many groups of `draw_small` to run.
@compute @workgroup_size(1)
fn count_small() {
    // `small` of `Arguments`
    let count = min(numbers[20], params.first.w);
    dispatch = vec3u(min(count, ROW), (count + ROW - 1u) / ROW, 1u);
}

// How many parts of a pixel positions are rounded to, as graphics cards do it.
const PARTS = 256.0;

struct Corner {
    place: vec2i,
    depth: f32,
}

// A cluster has at most 256 vertices, because its triangles have 8 bits for each.
var<workgroup> corners: array<Corner, 256>;

fn edge(a: vec2i, b: vec2i, p: vec2i) -> i32 {
    return (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
}

// A pixel in the middle of an edge belongs to only one of the triangles beside it.
fn is_top_or_left(a: vec2i, b: vec2i) -> bool {
    return b.y < a.y || (b.y == a.y && b.x > a.x);
}

@compute @workgroup_size(128)
fn draw_small(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) index: u32,
) {
    let at = group.y * ROW + group.x;
    if at >= min(numbers[20], params.first.w) {
        return;
    }
    let place = params.first.w * 3u + at;
    let item = visible_clusters[place];
    let cluster = clusters[item.cluster];
    let vertex_count = cluster.counts & 0xffffu;
    let size = frame.size.xy;
    for (var i = index; i < vertex_count; i += 128u) {
        let vertex = cluster_vertices[cluster_data[cluster.first + i]];
        let object = &objects[item.object];
        let still = transform_point((*object).model, vec3f(vertex.x, vertex.y, vertex.z));
        let world = swayed(*object, (*object).model, still, frame.jitter.z);
        let clip = frame.view_projection * vec4f(world, 1.0);
        let screen = (clip.xy / clip.w * vec2f(0.5, -0.5) + 0.5) * size;
        corners[i] = Corner(vec2i(round(screen * PARTS)), clip.z / clip.w);
    }
    workgroupBarrier();
    if index >= cluster.counts >> 16u {
        return;
    }
    let packed = cluster_data[cluster.first + vertex_count + index];
    let a = corners[packed & 0xffu];
    var b = corners[(packed >> 8u) & 0xffu];
    var c = corners[(packed >> 16u) & 0xffu];
    var area = edge(a.place, b.place, c.place);
    if area == 0 || area > 0 && kinds[objects[item.object].batch] == 0u {
        return;
    }
    if area < 0 {
        let other = b;
        b = c;
        c = other;
        area = -area;
    }
    // The first and the last pixel whose middle can be inside.
    let low = min(a.place, min(b.place, c.place));
    let high = max(a.place, max(b.place, c.place));
    let first = max((low + 127) >> vec2u(8u), vec2i(0));
    let last = min((high - 128) >> vec2u(8u), vec2i(size) - 1);
    let least = vec3i(
        select(1, 0, is_top_or_left(b.place, c.place)),
        select(1, 0, is_top_or_left(c.place, a.place)),
        select(1, 0, is_top_or_left(a.place, b.place)));
    let name = place * 128u + index + 1u;
    for (var y = first.y; y <= last.y; y++) {
        for (var x = first.x; x <= last.x; x++) {
            let p = vec2i(x, y) * 256 + 128;
            let parts = vec3i(
                edge(b.place, c.place, p), edge(c.place, a.place, p), edge(a.place, b.place, p));
            if any(parts < least) {
                continue;
            }
            let depth = dot(vec3f(parts), vec3f(a.depth, b.depth, c.depth)) / f32(area);
            let value = (u64(bitcast<u32>(max(depth, 0.0))) << 32u) | u64(name);
            atomicMax(&pixels[u32(y) * u32(size.x) + u32(x)], value);
        }
    }
}
