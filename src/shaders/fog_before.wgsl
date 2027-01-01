// The fog between the camera and something that is drawn after the air. For shaders that say
// `//#use fog_before` and have `fog_cells`, which air.wgsl fills, and `linear_sampler`.

// Must match `NEAREST` and `FARTHEST` in air.wgsl.
const FOG_NEAREST = 0.5;
const FOG_FARTHEST = 400.0;
const NO_FOG = vec4f(0.0, 0.0, 0.0, 1.0);

// The light of the fog before something, and how much shines through that. With `volumetrics`, none if
// `fog_cells` is only a stand-in, because air.wgsl adds it later.
fn fog_before(uv: vec2f, direction: vec3f, distance: f32) -> vec4f {
    if !uses(USE_VOLUMETRICS) {
        let light = fog(vec3f(0.0), direction, distance);
        return vec4f(light, saturate(fog(vec3f(1.0), direction, distance).g - light.g));
    }
    let deep = f32(textureDimensions(fog_cells).z);
    if deep < 2.0 {
        return NO_FOG;
    }
    let slice = log(max(distance, FOG_NEAREST) / FOG_NEAREST) / log(FOG_FARTHEST / FOG_NEAREST);
    let place = clamp(slice, 0.0, 1.0) - 0.5 / deep;
    let near = textureSampleLevel(
        fog_cells, linear_sampler, vec3f(uv, max(place, 0.5 / deep)), 0.0);
    if distance <= FOG_FARTHEST {
        return near;
    }
    // As in air.wgsl, what is further away than the cells fades into the sky.
    let start = frame.camera_position.y + direction.y * FOG_FARTHEST;
    let end = frame.camera_position.y + direction.y * distance;
    let visible = exp(-fog_depth(start, end, distance - FOG_FARTHEST));
    return vec4f(near.rgb + near.a * (1.0 - visible) * background(direction), near.a * visible);
}

