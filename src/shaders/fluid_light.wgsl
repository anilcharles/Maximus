//#use clouds
//#use sun_reaches
//#use fluid
// How much light gets to each part of a grid, through the smoke between it and the light. rgb: from everywhere
// and from lamps, a: how much of the sun.

@group(0) @binding(7) var<storage, read> lights: array<Light>;
@group(0) @binding(12) var shadow_map: texture_depth_2d_array;
@group(0) @binding(13) var shadow_sampler: sampler_comparison;
@group(0) @binding(14) var<uniform> views: array<View, VIEWS>;
@group(0) @binding(16) var linear_sampler: sampler;
@group(0) @binding(17) var<storage, read> lamps: array<u32>;
@group(0) @binding(32) var matter: texture_3d<f32>;
@group(0) @binding(36) var result: texture_storage_3d<rgba16float, write>;

// How much gets through on a way of this many meters. `start` is in meters from the corner.
fn through(start: vec3f, way: vec3f, far: f32, steps: u32) -> f32 {
    var smoke = 0.0;
    let size = fluid.cells * fluid.cell;
    for (var i = 0u; i < steps; i++) {
        // Close together at first, where it matters most.
        let part = (f32(i) + 0.5) / f32(steps);
        let place = (start + way * far * part * part) / size;
        if any(place < vec3f(0.0)) || any(place > vec3f(1.0)) {
            break;
        }
        smoke += textureSampleLevel(matter, linear_sampler, place, 0.0).x * 2.0 * part;
    }
    // Light that is scattered on goes further than what is never touched.
    return exp(-smoke * far / f32(steps) * fluid.thickness * 0.6);
}

@compute @workgroup_size(4, 4, 4)
fn light_up(@builtin(global_invocation_id) id: vec3u) {
    let size = fluid.cells * fluid.cell;
    let start = (vec3f(id) + 0.5) / vec3f(textureDimensions(result)) * size;
    let position = fluid.corner + start;
    let far = max(size.y, size.x);
    var around = vec3f(0.0);
    if uses(USE_SKY) {
        let open = through(start, vec3f(0.0, 1.0, 0.0), far, 6u);
        let sides = (through(start, vec3f(1.0, 0.0, 0.0), size.x, 4u)
            + through(start, vec3f(-1.0, 0.0, 0.0), size.x, 4u)
            + through(start, vec3f(0.0, 0.0, 1.0), size.z, 4u)
            + through(start, vec3f(0.0, 0.0, -1.0), size.z, 4u)) * 0.25;
        around = sky_irradiance(vec3f(0.0, 1.0, 0.0)) * (open * 0.35 + sides * 0.25)
            + sky_irradiance(vec3f(0.0, -1.0, 0.0)) * (sides * 0.25 + 0.15);
    }
    if uses(USE_LIGHTS) {
        for (var i = 1u; i <= lamps[0]; i++) {
            let light = lights[lamps[i]];
            let way = light.position - position;
            // Inside of smoke, a lamp isn't endlessly bright.
            let away = max(length(way), 0.12 * fluid.reach + 0.05);
            if away < light.range {
                let found = lamp_in_air(light, position, away) * 0.5;
                if max(found.r, max(found.g, found.b)) > 0.001 {
                    around += found * through(start, way / max(length(way), 1e-4), length(way), 5u);
                }
            }
        }
    }
    var sun = 0.0;
    if uses(USE_SUN) {
        sun = sun_reaches(position, 0.0005) * cloud_shadow(position);
        if sun > 0.0 {
            sun *= through(start, frame.sun_direction.xyz, far, 12u);
        }
    }
    textureStore(result, id, vec4f(around, sun));
}
