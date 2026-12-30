//#use probes
// Asks the probes how much bounced light arrives at every pixel.

@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var output: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, id.xy, 0);
    if depth == 0.0 {
        return;
    }
    let position = world_position((vec2f(id.xy) + 0.5) * frame.size.zw, depth);
    let normal = decode_direction(textureLoad(normal_texture, id.xy, 0).xy);
    let view = normalize(frame.camera_position.xyz - position);
    let light = probe_light(position, normal, view);
    // Where there are no probes, only the sky is known.
    let sky = select(vec3f(0.0), sky_irradiance(normal), uses(USE_SKY));
    textureStore(output, id.xy, vec4f(mix(sky, light.rgb, light.a), 1.0));
}
