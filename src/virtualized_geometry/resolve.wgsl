// Puts what small.wgsl drew into the G-buffer, as if the graphics card had drawn it. Comes after
// draw.wgsl.

// For each pixel the number of its triangle, and its depth: see `pixels` in small.wgsl.
@group(0) @binding(14) var<storage, read> pixels: array<vec2u>;

@vertex
fn vs_picture(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn cross2(a: vec2f, b: vec2f) -> f32 {
    return a.x * b.y - a.y * b.x;
}

// Where a corner is, in pixels.
fn on_screen(clip: vec3f) -> vec2f {
    return (clip.xy / clip.z * vec2f(0.5, -0.5) + 0.5) * frame.size.xy;
}

// How much each corner of a triangle counts at a pixel. Those far away count less.
fn parts_at(pixel: vec2f, a: VertexOutput, b: VertexOutput, c: VertexOutput) -> vec3f {
    let to_a = on_screen(a.now) - pixel;
    let to_b = on_screen(b.now) - pixel;
    let to_c = on_screen(c.now) - pixel;
    let parts = vec3f(cross2(to_b, to_c), cross2(to_c, to_a), cross2(to_a, to_b))
        / vec3f(a.now.z, b.now.z, c.now.z);
    return parts / (parts.x + parts.y + parts.z);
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

    let parts = parts_at(at.xy, a, b, c);
    let depth = bitcast<f32>(found.y);
    var in = a;
    in.clip_position = vec4f(at.xy, depth, 1.0);
    in.normal = mat3x3f(a.normal, b.normal, c.normal) * parts;
    in.now = mat3x3f(a.now, b.now, c.now) * parts;
    in.before = mat3x3f(a.before, b.before, c.before) * parts;
    let uvs = mat3x2f(a.uv, b.uv, c.uv);
    in.uv = uvs * parts;

    // How much changes from one pixel to the next.
    let right = parts_at(at.xy + vec2f(1.0, 0.0), a, b, c) - parts;
    let down = parts_at(at.xy + vec2f(0.0, 1.0), a, b, c) - parts;
    let world = mat3x3f(world_of(a), world_of(b), world_of(c));
    let place = Place(in.uv, uvs * right, uvs * down, world * right, world * down);

    let front = cross2(on_screen(b.now) - on_screen(a.now), on_screen(c.now) - on_screen(a.now)) < 0.0;
    var out = draw(in, front, place);
    out.depth = depth;
    return out;
}
