// Adds how far the sky moved in the picture to what is known about the surfaces. The shaders of
// Maximus work that out when they need it, but DLSS can't.

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    // One triangle that covers the whole picture, as far away as nothing is.
    let corner = vec2f(f32(index & 1u), f32(index >> 1u)) * 4.0 - 1.0;
    return vec4f(corner, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pixel: vec4f) -> @location(0) vec2f {
    // The sky only moves when the camera turns. As in upscale.wgsl.
    let uv = pixel.xy * frame.size.zw;
    let direction = world_position(uv, 1e-4) - frame.camera_position.xyz;
    let before = frame.previous_view_projection * vec4f(direction, 0.0);
    let here = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0) - frame.jitter.xy;
    return select(vec2f(0.0), (here - before.xy / before.w) * vec2f(0.5, -0.5), before.w > 0.0);
}
