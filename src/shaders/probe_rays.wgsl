//#use trace
//#use probes
// Every probe looks around: a group of 64 rays for each.

@group(0) @binding(1) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<storage, read> lights: array<Light>;

// Further than any probe has to know.
const FAR = 1000.0;

// Evenly spread over all directions. From "Spherical Fibonacci Mapping" (Keinert et al., 2015).
fn ray_direction(index: u32) -> vec3f {
    let turn = fract(f32(index) * 0.61803399) * 2.0 * PI;
    let z = 1.0 - (2.0 * f32(index) + 1.0) / f32(RAYS);
    let side = sqrt(saturate(1.0 - z * z));
    return vec3f(cos(turn) * side, sin(turn) * side, z);
}

// Light from one lamp, chosen by how much light it would send if nothing were in the way.
fn lamps(position: vec3f, normal: vec3f) -> vec3f {
    var total = 0.0;
    var chosen = 0u;
    var chosen_weight = 0.0;
    for (var i = 0u; i < frame.light_count; i++) {
        let to_light = lights[i].position - position;
        let distance = length(to_light);
        if distance >= lights[i].range {
            continue;
        }
        let color = lights[i].color;
        let weight = max(dot(normal, to_light / distance), 0.0) * falloff(distance, lights[i].range)
            * max(color.r, max(color.g, color.b));
        total += weight;
        if weight > 0.0 && random() * total < weight {
            chosen = i;
            chosen_weight = weight;
        }
    }
    if chosen_weight <= 0.0 {
        return vec3f(0.0);
    }
    let light = lights[chosen];
    let to_light = light.position - position;
    if trace(position, normalize(to_light), length(to_light) * 0.999, true).distance < MISSED {
        return vec3f(0.0);
    }
    let brightest = max(light.color.r, max(light.color.g, light.color.b));
    return light.color / brightest * total;
}

fn sun(position: vec3f, normal: vec3f) -> vec3f {
    let direction = frame.sun_direction.xyz;
    let light = frame.sun_color.rgb * max(dot(normal, direction), 0.0);
    if all(light <= vec3f(0.0)) || trace(position, direction, FAR, true).distance < MISSED {
        return vec3f(0.0);
    }
    return light;
}

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) ray: u32) {
    let probe = group.x;
    let counts = volume.counts;
    let slot = vec3u(probe % counts.x, probe / counts.x % counts.y, probe / (counts.x * counts.y));
    let origin = probe_position(probe_cell(slot));
    let direction = volume.rotation * ray_direction(ray);
    seed_random(vec2u(probe, ray), frame.number);
    let hit = trace(origin, direction, FAR, false);
    if hit.distance >= MISSED {
        let light = select(vec3f(0.0), sky(direction), uses(USE_SKY));
        textureStore(output, vec2u(ray, probe), vec4f(light, FAR));
        return;
    }
    var normal = hit_normal(hit);
    if hit.two_sided && dot(normal, direction) > 0.0 {
        normal = -normal;
    }
    if dot(normal, direction) > 0.0 {
        // The back of something: the probe is probably inside of it.
        textureStore(output, vec2u(ray, probe), vec4f(0.0, 0.0, 0.0, -max(hit.distance, 1e-3)));
        return;
    }
    let position = origin + direction * hit.distance + normal * 0.002;
    var light = vec3f(0.0);
    if uses(USE_LIGHTS) {
        light += lamps(position, normal);
    }
    if uses(USE_SUN) {
        light += sun(position, normal);
    }
    // What bounced before, up to the frame before this one.
    let bounced = probe_light(position, normal, -direction);
    light += bounced.rgb * bounced.a;
    let color = min(instances[hit.instance].color, vec3f(0.95));
    textureStore(output, vec2u(ray, probe), vec4f(light * color / PI, max(hit.distance, 1e-3)));
}
