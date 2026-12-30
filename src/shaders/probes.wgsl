// What the probes know, and how to ask them. See probes.rs.

// Must match `VolumeUniform` in probes.rs.
struct Volume {
    // The number of the first probe, now and in the frame before.
    first: vec3i,
    // How much of what a probe knew stays.
    memory: f32,
    previous_first: vec3i,
    counts: vec3u,
    spacing: vec3f,
    // Where the probe with the number 0, 0, 0 is.
    corner: vec3f,
    // Turns all rays, differently in every frame.
    rotation: mat3x3f,
}

@group(0) @binding(30) var<uniform> volume: Volume;
// rgb: the light from each direction, encoded with `encode_light`
// a: 1 if the probe is in the open, 0 if it is inside something
@group(0) @binding(31) var probe_light_texture: texture_2d<f32>;
// How far things are in each direction, and the square of that.
@group(0) @binding(32) var probe_distance_texture: texture_2d<f32>;
@group(0) @binding(33) var probe_sampler: sampler;

const MOST_PROBES = vec3u(16u, 8u, 16u);
const RAYS = 64u;
// The width of the square with all directions, with a border of one texel.
const LIGHT_TILE = 8u;
const DISTANCE_TILE = 16u;
// Light is stored like this because eyes notice differences in the dark more, and so does the
// mixing of old and new light.
const GAMMA = 5.0;

fn encode_light(light: vec3f) -> vec3f {
    return pow(max(light, vec3f(0.0)), vec3f(1.0 / GAMMA));
}

fn decode_light(stored: vec3f) -> vec3f {
    return pow(stored, vec3f(GAMMA));
}

// Where a probe is stored: always in the same place, wherever the volume moves.
fn probe_slot(cell: vec3i) -> vec3u {
    let counts = vec3i(volume.counts);
    return vec3u(((cell % counts) + counts) % counts);
}

// The probe that is stored in a place.
fn probe_cell(slot: vec3u) -> vec3i {
    let counts = vec3i(volume.counts);
    let offset = (((vec3i(slot) - volume.first) % counts) + counts) % counts;
    return volume.first + offset;
}

fn probe_position(cell: vec3i) -> vec3f {
    return volume.corner + vec3f(cell) * volume.spacing;
}

fn probe_tile(slot: vec3u) -> vec2u {
    return vec2u(slot.x + slot.z * volume.counts.x, slot.y);
}

fn probe_uv(slot: vec3u, direction: vec3f, tile: u32, size: vec2u) -> vec2f {
    let inside = (encode_direction(direction) * 0.5 + 0.5) * f32(tile - 2u) + 1.0;
    return (vec2f(probe_tile(slot) * tile) + inside) / vec2f(size);
}

// rgb: all light that arrives at a surface, according to the eight probes around it
// a: how much the probes know about this place, from 0 outside of their volume to 1
fn probe_light(position: vec3f, normal: vec3f, view: vec3f) -> vec4f {
    let light_size = textureDimensions(probe_light_texture);
    let distance_size = textureDimensions(probe_distance_texture);
    let least = min(volume.spacing.x, min(volume.spacing.y, volume.spacing.z));
    // Asking from a little off the surface keeps the surface itself from being in the way.
    let from_surface = position + (normal * 0.2 + view * 0.8) * least * 0.35;
    let place = (from_surface - volume.corner) / volume.spacing;
    let last = volume.first + vec3i(volume.counts) - 1;
    let base = clamp(vec3i(floor(place)), volume.first, last - 1);
    let part = saturate(place - vec3f(base));
    var sum = vec3f(0.0);
    var total = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let corner = vec3i(vec3u(i, i >> 1u, i >> 2u) & vec3u(1u));
        let cell = base + corner;
        let slot = probe_slot(cell);
        let there = probe_position(cell);
        let shares = mix(1.0 - part, part, vec3f(corner));
        let to_probe = normalize(there - position);
        // A probe behind the surface knows little about it.
        let facing = (dot(to_probe, normal) + 1.0) * 0.5;
        var weight = facing * facing + 0.2;
        // Chebyshev's inequality: how likely nothing is in between.
        let from_probe = from_surface - there;
        let distance = length(from_probe);
        let direction = from_probe / max(distance, 1e-4);
        let uv = probe_uv(slot, direction, DISTANCE_TILE, distance_size);
        let known = textureSampleLevel(probe_distance_texture, probe_sampler, uv, 0.0).xy;
        if distance > known.x {
            let variance = abs(known.x * known.x - known.y);
            let beyond = distance - known.x;
            let chance = variance / (variance + beyond * beyond);
            weight *= max(chance * chance * chance, 0.0);
        }
        // Very little should count as nothing, but without a sudden step.
        weight = max(weight, 1e-6);
        if weight < 0.2 {
            weight *= weight * weight * 25.0;
        }
        weight *= shares.x * shares.y * shares.z + 1e-4;
        let light_uv = probe_uv(slot, normal, LIGHT_TILE, light_size);
        let stored = textureSampleLevel(probe_light_texture, probe_sampler, light_uv, 0.0);
        weight *= step(0.5, stored.a);
        // Halfway to linear, which hides the steps between probes better.
        sum += pow(stored.rgb, vec3f(GAMMA * 0.5)) * weight;
        total += weight;
    }
    let light = sum / max(total, 1e-12);
    let outside = max(vec3f(volume.first) - place, place - vec3f(last));
    let furthest = max(outside.x, max(outside.y, outside.z));
    let known = select(0.0, saturate(2.0 - furthest), total > 0.0);
    return vec4f(light * light * PI, known);
}
