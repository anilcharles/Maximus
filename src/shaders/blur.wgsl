// Averages 4 x 4 results of gtao.wgsl that belong to the same surface. That removes the pattern it
// leaves, and fills in the pixels that it left out.

@group(0) @binding(1) var input: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var output: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2i(frame.size.xy);
    let pixel = vec2i(id.xy);
    if any(pixel >= size) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    // How much depth changes from pixel to pixel on this surface. It is linear on the screen.
    let slope = vec2f(
        smaller(
            textureLoad(depth_texture, min(pixel + vec2i(1, 0), size - 1), 0) - depth,
            depth - textureLoad(depth_texture, max(pixel - vec2i(1, 0), vec2i(0)), 0)),
        smaller(
            textureLoad(depth_texture, min(pixel + vec2i(0, 1), size - 1), 0) - depth,
            depth - textureLoad(depth_texture, max(pixel - vec2i(0, 1), vec2i(0)), 0)),
    );
    // There is one result for every second pixel. The ones around this pixel.
    let last = vec2i(textureDimensions(input)) - 1;
    let first = pixel / 2 - 2 + pixel % 2;
    var sum = 0.0;
    var total = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let result = clamp(first + vec2i(x, y), vec2i(0), last);
            let there = result * 2;
            let expected = depth + dot(slope, vec2f(there - pixel));
            let difference = abs(textureLoad(depth_texture, there, 0) - expected) / max(depth, 1e-7);
            let weight = max(1.0 - difference * 30.0, 0.0) + 1e-4;
            sum += textureLoad(input, result, 0).r * weight;
            total += weight;
        }
    }
    textureStore(output, pixel, vec4f(sum / total));
}

fn smaller(a: f32, b: f32) -> f32 {
    return select(b, a, abs(a) < abs(b));
}
