//#use probes
// Asks the probes for what the picture needs: how much the color of a pixel depends on each of them.
// Only one pixel of every 8 x 8, another each frame. Needs probe_asking.wgsl.

@group(0) @binding(1) var color_texture: texture_2d<f32>;
@group(0) @binding(2) var normal_texture: texture_2d<f32>;
@group(0) @binding(3) var depth_texture: texture_depth_2d;
// Still the last frame's.
@group(0) @binding(4) var hdr_texture: texture_2d<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    seed_random(id.xy, frame.number);
    let pixel = id.xy * 8u + vec2u(random2() * 8.0);
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    let normal = textureLoad(normal_texture, pixel, 0);
    if depth == 0.0 || normal.w > 0.0 {
        return;
    }
    let color = textureLoad(color_texture, pixel, 0);
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw, depth);
    let view = normalize(frame.camera_position.xyz - position);
    let direction = decode_direction(normal.xy);
    let luma = vec3f(0.2126, 0.7152, 0.0722);
    // How much the shown color changes with the light: the slope of a gamma of 2.2.
    let shown = max(dot(textureLoad(hdr_texture, pixel, 0).rgb, luma) * frame.zenith.w, 0.01);
    let slope = frame.zenith.w * pow(shown, 1.0 / 2.2 - 1.0) / 2.2 / PI;
    let matte = slope * dot(color.rgb, luma) * (1.0 - color.a);
    let mirror = slope * mix(0.04, dot(color.rgb, luma), color.a);
    let mirrored = reflect(-view, direction);
    let through = unpack_leaf(normal.w).x;
    let front = matte * (1.0 - through);
    ask_probes(position, direction, view, mirrored, front * front, mirror * mirror);
    if through > 0.0 {
        let back = matte * through;
        ask_probes(position, -direction, view, mirrored, back * back, 0.0);
    }
}
