// Puts what small.wgsl drew into the G-buffer, as if the graphics card had drawn it. Comes after
// draw.wgsl.

// For each pixel the number of its triangle, and its depth: see `pixels` in small.wgsl.
@group(0) @binding(14) var<storage, read> pixels: array<vec2u>;

@vertex
fn vs_picture(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn cross2(a: vec2i, b: vec2i) -> i32 {
    return a.x * b.y - a.y * b.x;
}

// Where a corner is, in parts of a pixel. Rounded as in small.wgsl: for a very thin triangle, other
// numbers could say that its other side is seen, or that the pixel is far outside.
fn on_screen(clip: vec3f) -> vec2i {
    return vec2i(round((clip.xy / clip.z * vec2f(0.5, -0.5) + 0.5) * frame.size.xy * 256.0));
}

// How much each corner of a triangle counts at a pixel. Those far away count less.
fn parts_at(pixel: vec2i, corners: array<vec2i, 3>, distances: vec3f) -> vec3f {
    let middle = pixel * 256 + 128;
    let to_a = corners[0] - middle;
    let to_b = corners[1] - middle;
    let to_c = corners[2] - middle;
    let parts = vec3f(vec3i(cross2(to_b, to_c), cross2(to_c, to_a), cross2(to_a, to_b))) / distances;
    let sum = parts.x + parts.y + parts.z;
    return parts / select(sum, 1.0, sum == 0.0);
}

// What changes from one pixel to the next, but never more than the whole triangle.
fn change(parts: vec3f) -> vec3f {
    let sizes = abs(parts);
    return parts / max(1.0, max(sizes.x, max(sizes.y, sizes.z)));
}

fn world_of(corner: VertexOutput) -> vec3f {
    return world_position(
        corner.clip_position.xy / corner.clip_position.w * vec2f(0.5, -0.5) + 0.5,
        corner.clip_position.z / corner.clip_position.w);
}

@fragment
fn fs_small(@builtin(position) at: vec4f) -> FragmentOutput {
    let found = pixels[u32(at.y) * u32(frame.size.x) + u32(at.x)];
    if found.x == 0u {
        discard;
    }
    let item = visible_clusters[(found.x - 1u) / 128u];
    let cluster = clusters[item.cluster];
    let packed = cluster_data[cluster.first + (cluster.counts & 0xffffu) + (found.x - 1u) % 128u];
    let a = corner_of(item, packed & 0xffu);
    let b = corner_of(item, (packed >> 8u) & 0xffu);
    let c = corner_of(item, (packed >> 16u) & 0xffu);

    let pixel = vec2i(at.xy);
    let corners = array(on_screen(a.now), on_screen(b.now), on_screen(c.now));
    let distances = vec3f(a.now.z, b.now.z, c.now.z);
    let parts = parts_at(pixel, corners, distances);
    let depth = bitcast<f32>(found.y);
    var in = a;
    in.clip_position = vec4f(at.xy, depth, 1.0);
    in.normal = mat3x3f(a.normal, b.normal, c.normal) * parts;
    in.now = mat3x3f(a.now, b.now, c.now) * parts;
    in.before = mat3x3f(a.before, b.before, c.before) * parts;
    let uvs = mat3x2f(a.uv, b.uv, c.uv);
    in.uv = uvs * parts;

    // How much changes from one pixel to the next.
    let right = change(parts_at(pixel + vec2i(1, 0), corners, distances) - parts);
    let down = change(parts_at(pixel + vec2i(0, 1), corners, distances) - parts);
    let world = mat3x3f(world_of(a), world_of(b), world_of(c));
    let place = Place(in.uv, uvs * right, uvs * down, world * right, world * down);

    let front = cross2(corners[1] - corners[0], corners[2] - corners[0]) < 0;
    var out = draw(in, front, place);
    out.depth = depth;
    return out;
}
