// Smaller and smaller pictures of the depth, where each pixel is the farthest of those it covers.

@group(0) @binding(0) var whole: texture_depth_2d;
@group(0) @binding(1) var larger: texture_2d<f32>;
@group(0) @binding(2) var smaller: texture_storage_2d<r32float, write>;

// The pixels that one of the smaller picture covers, also partly.
fn covered(pixel: vec2u, size: vec2u) -> vec4u {
    let small = textureDimensions(smaller);
    let first = pixel * size / small;
    let last = ((pixel + 1u) * size + small - 1u) / small;
    return vec4u(first, min(last, size));
}

@compute @workgroup_size(8, 8)
fn shrink_depth(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(smaller)) {
        return;
    }
    let part = covered(id.xy, textureDimensions(whole));
    var farthest = 1.0;
    for (var y = part.y; y < part.w; y++) {
        for (var x = part.x; x < part.z; x++) {
            farthest = min(farthest, textureLoad(whole, vec2u(x, y), 0));
        }
    }
    textureStore(smaller, id.xy, vec4f(farthest));
}

@compute @workgroup_size(8, 8)
fn shrink(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(smaller)) {
        return;
    }
    let part = covered(id.xy, textureDimensions(larger));
    var farthest = 1.0;
    for (var y = part.y; y < part.w; y++) {
        for (var x = part.x; x < part.z; x++) {
            farthest = min(farthest, textureLoad(larger, vec2u(x, y), 0).r);
        }
    }
    textureStore(smaller, id.xy, vec4f(farthest));
}
