// Turns the large pictures of a mesh into the small ones that impostors are drawn with.

// Must match the constant in impostors.rs.
const SAMPLES = 4u;

// What gbuffer.wgsl drew.
@group(0) @binding(1) var color_in: texture_2d<f32>;
@group(0) @binding(2) var normal_in: texture_2d<f32>;
@group(0) @binding(3) var depth_in: texture_depth_2d;
// See impostors.wgsl for what is in them.
@group(0) @binding(4) var colors: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(5) var shapes: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(6) var depths: texture_storage_2d<rgba8unorm, write>;
// The row of pictures.
@group(0) @binding(7) var<uniform> row: vec4u;
// The next larger version of each picture.
@group(0) @binding(8) var large_colors: texture_2d<f32>;
@group(0) @binding(9) var large_shapes: texture_2d<f32>;
@group(0) @binding(10) var large_depths: texture_2d<f32>;

@compute @workgroup_size(8, 8)
fn take(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= IMPOSTOR_SIDES * IMPOSTOR_TILE || id.y >= IMPOSTOR_TILE {
        return;
    }
    let direction = impostor_direction(row.x * IMPOSTOR_SIDES + id.x / IMPOSTOR_TILE);
    let axes = impostor_axes(direction);
    var color = vec3f(0.0);
    var normal = vec3f(0.0);
    var values = vec3f(0.0);
    var count = 0.0;
    for (var i = 0u; i < SAMPLES * SAMPLES; i++) {
        let pixel = id.xy * SAMPLES + vec2u(i % SAMPLES, i / SAMPLES);
        let depth = textureLoad(depth_in, pixel, 0);
        if depth == 0.0 {
            continue;
        }
        let seen = textureLoad(color_in, pixel, 0);
        let shape = textureLoad(normal_in, pixel, 0);
        color += seen.rgb;
        normal += decode_direction(shape.xy);
        values += vec3f(depth, shape.z, seen.a);
        count += 1.0;
    }
    let covered = count / f32(SAMPLES * SAMPLES);
    let most = max(count, 1.0);
    let bent = normalize(normal + direction * 1e-3) * axes;
    let place = id.xy + vec2u(0u, row.x * IMPOSTOR_TILE);
    textureStore(colors, place, vec4f(sqrt(color / most), 1.0) * covered);
    textureStore(shapes, place,
        vec4f(bent * 0.5 + 0.5, values.y / most, values.z / most) * covered);
    textureStore(depths, place, vec4f(values.x / most * covered, covered, 0.0, 0.0));
}

@compute @workgroup_size(8, 8)
fn shrink(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(colors)) {
        return;
    }
    var color = vec4f(0.0);
    var shape = vec4f(0.0);
    var depth = vec4f(0.0);
    for (var i = 0u; i < 4u; i++) {
        let pixel = id.xy * 2u + vec2u(i % 2u, i / 2u);
        let seen = textureLoad(large_colors, pixel, 0);
        color += vec4f(seen.rgb * seen.rgb / max(seen.a, 0.001), seen.a);
        shape += textureLoad(large_shapes, pixel, 0);
        depth += textureLoad(large_depths, pixel, 0);
    }
    color /= 4.0;
    // Colors are averaged as light, and stored as its root.
    let root = sqrt(color.rgb / max(color.a, 0.001)) * color.a;
    textureStore(colors, id.xy, vec4f(root, color.a));
    textureStore(shapes, id.xy, shape / 4.0);
    textureStore(depths, id.xy, depth / 4.0);
}
