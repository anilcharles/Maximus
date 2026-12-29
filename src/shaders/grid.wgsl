// Lines on the floor, a meter apart, to see where things are while editing. Objects hide them.

@group(0) @binding(1) var depth_texture: texture_depth_2d;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    // One triangle that covers the whole picture.
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOutput;
    out.clip_position = vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    // Without the shift that upscaling adds to every frame, or the lines would shake.
    let slope = (in.uv * 2.0 - 1.0) * vec2f(1.0, -1.0) * frame.slopes.xy;
    let along = (vec4f(slope, -1.0, 0.0) * frame.view).xyz;
    let height = frame.camera_position.y;
    // How far in front of the camera the floor is.
    let distance = -height / along.y;
    // From high above, only every tenth or hundredth line.
    let step = pow(10.0, max(floor(log2(max(abs(height), 1.0) / 6.0) / log2(10.0)), 0.0));
    let place = (frame.camera_position.xyz + along * distance).xz / step;
    let width = max(fwidth(place), vec2f(1e-6));
    let lines = 1.0 - min(abs(fract(place - 0.5) - 0.5) / width, vec2f(1.0));
    // Fades out before the lines are too close together.
    let fade = clamp(1.0 - length(along) * distance / (28.0 * step), 0.0, 1.0);
    let depth = textureLoad(depth_texture, vec2u(in.uv * frame.size.xy), 0);
    let scene = frame.slopes.z / max(depth, 1e-9);
    let hidden = distance <= 0.0 || scene < distance * 0.997;
    return vec4f(select(max(lines.x, lines.y) * fade * 0.07, 0.0, hidden));
}
