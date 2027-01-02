//#use particle_look
// Lights the particles of the path tracer once for each of them, with rays instead of shadow maps. The view
// of them that particle_veil.wgsl draws has no noise because of that.

@group(0) @binding(1) var world: acceleration_structure;
@group(0) @binding(2) var<storage, read_write> items: array<Item>;
@group(0) @binding(3) var<storage, read> lights: array<Light>;
@group(0) @binding(4) var<storage, read> drawn: array<u32>;
// How many lamps are near enough, and their numbers
@group(0) @binding(5) var<storage, read> lamps: array<u32>;
@group(0) @binding(10) var particle_noise: texture_3d<f32>;
@group(0) @binding(11) var particle_sampler: sampler;

// Must match the mask in rays.rs.
const NOT_GLOWING = 1u;

fn is_free(origin: vec3f, direction: vec3f, distance: f32) -> f32 {
    var query: ray_query;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_CULL_NO_OPAQUE;
    rayQueryInitialize(&query, world, RayDesc(flags, NOT_GLOWING, 0.0, distance, origin, direction));
    while rayQueryProceed(&query) {}
    return f32(rayQueryGetCommittedIntersection(&query).kind == RAY_QUERY_INTERSECTION_NONE);
}

@compute @workgroup_size(64)
fn light_up(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= drawn[6] {
        return;
    }
    let item = items[id.x];
    let kind = item.kind & 0xffu;
    if item.alpha <= 0.001 || kind == SPARKS || kind == FIRE {
        return;
    }
    var around = vec3f(0.0);
    if uses(USE_SKY) {
        // Less of it gets below a roof.
        let open = is_free(item.position, vec3f(0.0, 1.0, 0.0), 1.0e4);
        around = mix(0.25, 1.0, open) * 0.5
            * (sky_irradiance(vec3f(0.0, 1.0, 0.0)) + sky_irradiance(vec3f(0.0, -1.0, 0.0)));
    }
    if uses(USE_LIGHTS) {
        for (var i = 1u; i <= lamps[0]; i++) {
            let light = lights[lamps[i]];
            let way = light.position - item.position;
            let away = length(way);
            if away >= light.range || away < 1e-4 {
                continue;
            }
            let found = light.color * falloff(max(away, item.radius * 0.5 + 0.05), light.range) * 0.5;
            if max(found.r, max(found.g, found.b)) > 0.002 {
                around += found * is_free(item.position, way / away, away - light.size);
            }
        }
    }
    var sun = vec3f(0.0);
    if uses(USE_SUN) {
        sun = frame.sun_color.rgb * 0.5 * is_free(item.position, frame.sun_direction.xyz, 1.0e4);
    }
    // As particles.wgsl does it.
    var light = item.around / PI * (around + sun);
    if kind == RAIN {
        light = item.around * (around * 0.3 + sun * 0.15);
    } else if kind == DUST {
        light *= 3.0;
    }
    items[id.x].sun = light;
}
