//#use rays
//#use probes
//#use patches
// Follows a ray for each pixel of a smooth surface whose reflection is not in the picture, and lights what it
// hits. See reflections.rs.

@group(0) @binding(8) var depth_texture: texture_depth_2d;
@group(0) @binding(9) var normal_texture: texture_2d<f32>;
// What reflections.wgsl found in the picture, and in alpha how much of it is known
@group(0) @binding(10) var in_picture: texture_2d<f32>;
// rgb: the light, a: how far away it is. Less than 0 if nothing was looked for.
@group(0) @binding(11) var output: texture_storage_2d<rgba16float, write>;

// Must match reflections.wgsl.
const ROUGH = vec2f(0.45, 0.65);
const ENOUGH = 0.98;
const FARTHEST = 6.0e4;

// Light from all lamps. Only one of them is asked if something is in its way, more often a bright one, so
// shadows are uneven, and colors where lamps of different colors meet.
fn all_lamps(hit: Hit) -> vec3f {
    let picked = lamplight(hit);
    let is_lit = any(picked > vec3f(0.0)) && !is_dark(picked);
    return select(vec3f(0.0), picked, is_lit);
}

// What is in the mirror, where the surface there mirrors nothing itself but the sky and what the probes know
fn lit(hit: Hit, direction: vec3f) -> vec3f {
    let surface = hit.surface;
    // Unlit materials look the same everywhere.
    if hit.emission > 0.0 {
        return surface.color * hit.emission + hit.glow;
    }
    var light = hit.glow;
    if uses(USE_SUN) {
        var found = sunlight(hit);
        if any(found > vec3f(0.0)) && is_dark(found) {
            found = vec3f(0.0);
        }
        light += found;
    }
    if uses(USE_LIGHTS) {
        light += all_lamps(hit);
    }
    let away = reflect(direction, surface.normal);
    var around = vec3f(0.0);
    var mirrored = vec3f(0.0);
    if uses(USE_SKY) {
        around = sky_irradiance(surface.normal);
        mirrored = sky_reflection(away, surface.roughness);
    }
    if uses(USE_GI) && frame.probe_levels[0].w > 0.0 {
        let known = probe_light_at(surface.position, surface.normal, -direction, away);
        if known.ready {
            around = known.diffuse;
            mirrored = known.mirrored / PI;
        }
    }
    let metal = surface.metallic;
    light += around * surface.color * (1.0 - metal) * (1.0 - surface.occluded) / PI;
    light += mirrored * mix(vec3f(0.04 * (1.0 - surface.roughness)), surface.color, metal);
    return light;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    let surface = textureLoad(normal_texture, pixel, 0);
    let known = textureLoad(in_picture, pixel, 0).a;
    if depth == 0.0 || surface.w > 0.0 || surface.z >= ROUGH.y || known >= ENOUGH {
        textureStore(output, pixel, vec4f(0.0, 0.0, 0.0, -1.0));
        return;
    }
    seed_random(pixel, frame.number);
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw, depth);
    let normal = decode_direction(surface.xy);
    let to_surface = position - frame.camera_position.xyz;
    let distance = length(to_surface);
    let direction = reflect(to_surface / distance, normal);
    let origin = position + normal * (0.003 + 0.002 * distance);
    var hit: Hit;
    if !trace(origin, direction, NOT_GLOWING, &hit) {
        var sky = vec3f(0.0);
        if uses(USE_SKY) {
            sky = sky_reflection(direction, surface.z);
        }
        textureStore(output, pixel, vec4f(sky, FARTHEST));
        return;
    }
    if hit.inside {
        textureStore(output, pixel, vec4f(0.0, 0.0, 0.0, -1.0));
        return;
    }
    // What is in the picture has its fog too.
    var light = fog(lit(hit, direction), direction, hit.distance);
    if !is_finite(light) {
        light = vec3f(0.0);
    }
    textureStore(output, pixel, vec4f(min(light, vec3f(6.0e4)), min(hit.distance, FARTHEST)));
}
