// Starts a part of the sun's shadow map with what the last frame already had of it.

@group(0) @binding(1) var known: texture_depth_2d;
// How far it moved, in texels.
@group(0) @binding(2) var<uniform> moved: vec4i;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.5, 1.0);
}

@fragment
fn fs_main(@builtin(position) pixel: vec4f) -> @builtin(frag_depth) f32 {
    let place = vec2i(pixel.xy) + moved.xy;
    if any(place < vec2i(0)) || any(place >= vec2i(textureDimensions(known))) {
        // Nothing is drawn here yet.
        return 1.0;
    }
    return textureLoad(known, place, 0);
}
