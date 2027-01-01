//#use rays
//#use probes
// Follows rays from some of the probes to see how much light comes from where they hit. What the
// probes knew before lights that place too, so light bounces once more with every turn.

// Must match probes.rs.
const RAYS = 64u;

struct Ray {
    direction: vec3f,
    // Less than 0 if the ray started inside something solid.
    distance: f32,
    light: vec3f,
}

@group(0) @binding(8) var<storage, read_write> rays: array<Ray>;

fn probe_cell(probe: u32) -> vec4i {
    let level = probe / PROBES_PER_LEVEL;
    let slot = vec3i(vec3u(probe, probe / 128u, probe / 16u) & vec3u(15u, 15u, 7u)).xzy;
    let first = vec3i(frame.probe_levels[level].xyz);
    return vec4i(first + ((slot - first) & (PROBE_COUNT - 1)), i32(level));
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let probe = probe_in_turn(id.y);
    if probe == NO_PROBE {
        return;
    }
    let cell = probe_cell(probe);
    let origin = (vec3f(cell.xyz) + 0.5) * frame.probe_levels[cell.w].w;

    // Evenly around the probe, turned to a different side every time.
    seed_random(vec2u(probe, 0u), frame.number);
    let spread = random2();
    let turned = random();
    let up = 1.0 - 2.0 * spread.x;
    let angle = spread.y * 2.0 * PI;
    let side = sqrt(max(1.0 - up * up, 0.0));
    let around = basis(vec3f(side * cos(angle), side * sin(angle), up));
    let height = 1.0 - (2.0 * f32(id.x) + 1.0) / f32(RAYS);
    let radius = sqrt(1.0 - height * height);
    let step = f32(id.x) * 2.39996323 + turned * 2.0 * PI;
    let direction = around * vec3f(radius * cos(step), radius * sin(step), height);
    seed_random(vec2u(probe, id.x + 1u), frame.number);

    var ray: Ray;
    ray.direction = direction;
    ray.distance = 1.0e5;
    var hit: Hit;
    if !trace(origin, direction, NOT_GLOWING, &hit) {
        if uses(USE_SKY) {
            ray.light = sky(direction);
        }
    } else if hit.inside {
        ray.distance = -hit.distance;
    } else {
        ray.distance = hit.distance;
        ray.light += hit.glow;
        // As if everything were matte: a mirrored lamp is too rare to be found evenly.
        hit.surface.roughness = 1.0;
        hit.surface.metallic = 0.0;
        // The same for varnish, whose sparks would fill a probe with light.
        hit.only_matte = hit.surface.special;
        if uses(USE_SUN) {
            let found = sunlight(hit);
            ray.light += select(found, vec3f(0.0), is_dark(found));
        }
        if uses(USE_LIGHTS) {
            let found = lamplight(hit);
            ray.light += select(found, vec3f(0.0), is_dark(found));
        }
        let around_hit = probe_light_at(
            hit.surface.position, hit.surface.normal, -direction, hit.surface.normal);
        ray.light += around_hit.diffuse * hit.surface.color * (1.0 - hit.surface.occluded) / PI;
        pass_demand_on(probe, direction, hit.surface);
    }
    // One broken value would stay in the probes, and spread to all of them until everything is black.
    if !is_finite(ray.light) {
        ray.light = vec3f(0.0);
    }
    rays[id.y * RAYS + id.x] = ray;
}
