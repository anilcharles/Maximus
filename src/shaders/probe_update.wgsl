//#use probes
// Mixes what the rays found into what the probes know.

@group(0) @binding(1) var rays: texture_2d<f32>;
@group(0) @binding(2) var old: texture_2d<f32>;
@group(0) @binding(3) var next: texture_storage_2d<rgba16float, write>;

fn ray_direction(index: u32) -> vec3f {
    let turn = fract(f32(index) * 0.61803399) * 2.0 * PI;
    let z = 1.0 - (2.0 * f32(index) + 1.0) / f32(RAYS);
    let side = sqrt(saturate(1.0 - z * z));
    return volume.rotation * vec3f(cos(turn) * side, sin(turn) * side, z);
}

struct Texel {
    // The place of the rays of its probe.
    probe: u32,
    direction: vec3f,
    // How much of the old value stays.
    memory: f32,
}

fn texel(pixel: vec2u, tile: u32) -> Texel {
    let counts = volume.counts;
    let place = pixel / tile;
    let slot = vec3u(place.x % counts.x, place.y, place.x / counts.x);
    // The border has the directions that continue on the other side of an edge.
    var p = (vec2f(pixel % tile) - 0.5) / f32(tile - 2u) * 2.0 - 1.0;
    if abs(p.x) > 1.0 {
        p = vec2f(sign(p.x) * 2.0 - p.x, -p.y);
    }
    if abs(p.y) > 1.0 {
        p = vec2f(-p.x, sign(p.y) * 2.0 - p.y);
    }
    // A probe that came into the volume knows nothing yet.
    let cell = probe_cell(slot) - volume.previous_first;
    let known = all(cell >= vec3i(0)) && all(cell < vec3i(counts));
    return Texel(
        slot.x + (slot.y + slot.z * counts.y) * counts.x,
        decode_direction(p),
        select(0.0, volume.memory, known),
    );
}

@compute @workgroup_size(8, 8)
fn update_light(@builtin(global_invocation_id) id: vec3u) {
    let here = texel(id.xy, LIGHT_TILE);
    var sum = vec3f(0.0);
    var total = 0.0;
    var backs = 0.0;
    for (var ray = 0u; ray < RAYS; ray++) {
        let found = textureLoad(rays, vec2u(ray, here.probe), 0);
        if found.a < 0.0 {
            backs += 1.0;
            continue;
        }
        let weight = max(dot(ray_direction(ray), here.direction), 0.0);
        sum += found.rgb * weight;
        total += weight;
    }
    let is_open = select(1.0, 0.0, backs > f32(RAYS) * 0.25);
    let light = encode_light(sum / max(total, 1e-4));
    let before = textureLoad(old, id.xy, 0);
    var memory = here.memory;
    // Follow large changes faster, such as a lamp that is switched on.
    let change = abs(light - before.rgb);
    if max(change.r, max(change.g, change.b)) > 0.25 {
        memory = min(memory, 0.85);
    }
    textureStore(next, id.xy, vec4f(mix(light, before.rgb, memory), mix(is_open, before.a, memory)));
}

@compute @workgroup_size(8, 8)
fn update_distance(@builtin(global_invocation_id) id: vec3u) {
    let here = texel(id.xy, DISTANCE_TILE);
    // Probes are only asked about places closer than this.
    let furthest = length(volume.spacing) * 1.5;
    var sum = vec2f(0.0);
    var total = 0.0;
    for (var ray = 0u; ray < RAYS; ray++) {
        let cosine = max(dot(ray_direction(ray), here.direction), 0.0);
        let weight = pow(cosine, 50.0);
        if weight < 1e-5 {
            continue;
        }
        let distance = min(abs(textureLoad(rays, vec2u(ray, here.probe), 0).a), furthest);
        sum += vec2f(distance, distance * distance) * weight;
        total += weight;
    }
    let before = textureLoad(old, id.xy, 0).xy;
    let found = select(before, sum / max(total, 1e-5), total > 1e-5);
    textureStore(next, id.xy, vec4f(mix(found, before, here.memory), 0.0, 0.0));
}
