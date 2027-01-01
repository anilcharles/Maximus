// Finds places in the picture of what is behind a surface. For shaders that say
// `//#use picture_below` and have `depth_below`.

// Further than anything where there is only sky.
fn distance_below(uv: vec2f) -> f32 {
    let size = vec2f(textureDimensions(depth_below));
    let pixel = vec2u(clamp(uv * size, vec2f(0.0), size - 1.0));
    return view_distance(textureLoad(depth_below, pixel, 0));
}

// xy: the place in the picture, z: how far away
fn on_picture(position: vec3f) -> vec3f {
    let clip = frame.view_projection * vec4f(position, 1.0);
    return vec3f(clip.xy / clip.w * vec2f(0.5, -0.5) + 0.5, clip.w);
}

