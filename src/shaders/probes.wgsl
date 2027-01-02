// Reads the light around a surface from the probes. For shaders that say `//#use probes`.
//
// From "Dynamic Diffuse Global Illumination with Ray-Traced Irradiance Fields" (Majercik et al.,
// 2019). The probes are in grids around the camera, each one larger and coarser than the last.
// A probe stays where it is in the world: when the camera moves on, those that are left behind
// are used again on the other side.

// Must match probes.rs.
const PROBE_COUNT = vec3i(16, 8, 16);
const PROBES_PER_LEVEL = 2048u;
const PROBES = PROBES_PER_LEVEL * PROBE_LEVELS;
// How many probes are next to each other in the textures.
const PROBE_COLUMNS = 128u;
// The texels of a probe in each direction, with an edge of 1.
const LIGHT_TILE = 8u;
const DISTANCE_TILE = 16u;

// All light on a surface, for each direction that it can face.
@group(0) @binding(13) var probe_light: texture_2d<f32>;
// How far a probe can see. x: distance, y: its square.
@group(0) @binding(14) var probe_distance: texture_2d<f32>;
// xyz: the cell of the world that a probe is in. w: how many times it was lit, or less than 0
// if it is inside something solid.
@group(0) @binding(15) var<storage, read> probe_states: array<vec4i>;
@group(0) @binding(16) var probe_sampler: sampler;

fn probe_index(level: u32, cell: vec3i) -> u32 {
    let slot = vec3u(cell & (PROBE_COUNT - 1));
    return level * PROBES_PER_LEVEL + (slot.z * 8u + slot.y) * 16u + slot.x;
}

// Where a probe's texture shows a direction.
fn probe_place(probe: u32, tile: u32, size: vec2u, direction: vec3f) -> vec2f {
    let corner = vec2u(probe % PROBE_COLUMNS, probe / PROBE_COLUMNS) * tile;
    let place = (encode_direction(direction) * 0.5 + 0.5) * f32(tile - 2u) + 1.0;
    return (vec2f(corner) + place) / vec2f(size);
}

struct ProbeLight {
    // All light on the surface.
    diffuse: vec3f,
    // All light on a surface that faces where this one mirrors.
    mirrored: vec3f,
    // How much of it is known, from 0 to 1. The light has been multiplied by it.
    known: f32,
    // False if no probe nearby was ever lit, or those that were know too little while others wait. Then the
    // light of the sky stands in.
    ready: bool,
    // A probe nearby was not lit yet.
    waits: bool,
}

// How much a probe counts for a surface. `facing`: the cosine of the angle to it. `known`: how far it
// can see that way, and the square of that. `shares`: how near it is along x, y and z, from 0 to 1.
fn probe_weight(facing: f32, distance: f32, known: vec2f, shares: vec3f) -> f32 {
    // Probes behind the surface count less.
    let front = facing * 0.5 + 0.5;
    var weight = front * front + 0.05;
    // How likely it is that nothing is in between, by Chebyshev's inequality.
    if distance > known.x {
        let variance = abs(known.y - known.x * known.x);
        let beyond = distance - known.x;
        let chance = variance / (variance + beyond * beyond);
        weight *= chance * chance * chance;
    }
    // Next to nothing should be nothing: it can be very bright on the other side of a wall.
    if weight < 0.2 {
        weight *= weight * weight * 25.0;
    }
    // Never nothing, for when the nearest probes are all in a wall.
    let near = max(shares, vec3f(0.01));
    weight *= near.x * near.y * near.z;
    // Again for probes that are far away too, but less.
    return weight * weight / (weight + 0.02);
}

// The light at the 8 probes around a surface, without those that can't see it.
fn probe_level_light(
    level: u32, position: vec3f, normal: vec3f, view: vec3f, mirrored: vec3f,
) -> ProbeLight {
    let spacing = frame.probe_levels[level].w;
    let first = vec3i(frame.probe_levels[level].xyz);
    // A little away from the surface, or it would block its own light, and the probes around it
    // could all be behind it.
    let seen = position + (normal * 0.2 + view * 0.8) * 0.5 * spacing;
    let place = seen / spacing - 0.5 - vec3f(first);
    let near = floor(place);
    let part = place - near;
    let light_size = textureDimensions(probe_light);
    let distance_size = textureDimensions(probe_distance);
    var sum = ProbeLight();
    for (var i = 0u; i < 8u; i++) {
        let offset = vec3i(vec3u(i, i >> 1u, i >> 2u) & vec3u(1u));
        let cell = first + vec3i(near) + offset;
        let probe = probe_index(level, cell);
        let state = probe_states[probe];
        if state.w == 0 || any(state.xyz != cell) {
            sum.waits = true;
            continue;
        }
        sum.ready = true;
        if state.w < 0 {
            continue;
        }
        let probe_position = (vec3f(cell) + 0.5) * spacing;

        let to_surface = seen - probe_position;
        let known = textureSampleLevel(probe_distance, probe_sampler,
            probe_place(probe, DISTANCE_TILE, distance_size, to_surface), 0.0).xy;
        let facing = dot(normalize(probe_position - position), normal);
        let shares = mix(1.0 - part, part, vec3f(offset));
        let weight = probe_weight(facing, length(to_surface), known, shares);
        sum.diffuse += weight * textureSampleLevel(probe_light, probe_sampler,
            probe_place(probe, LIGHT_TILE, light_size, normal), 0.0).rgb;
        sum.mirrored += weight * textureSampleLevel(probe_light, probe_sampler,
            probe_place(probe, LIGHT_TILE, light_size, mirrored), 0.0).rgb;
        sum.known += weight;
    }
    // Hardly any probe sees the surface: rather ask a coarser grid. Sooner if others still wait, which
    // may see it better.
    let known = saturate(sum.known * select(1.0e5, 10.0, sum.waits));
    let scale = known / max(sum.known, 1e-12);
    return ProbeLight(sum.diffuse * scale, sum.mirrored * scale, known, sum.ready, sum.waits);
}

// How far a place is inside a grid, from 0 at its edge to 1.
fn inside_level(level: u32, position: vec3f) -> f32 {
    let place = position / frame.probe_levels[level].w - 0.5 - frame.probe_levels[level].xyz;
    let edges = min(place, vec3f(PROBE_COUNT - 1) - place);
    return saturate(min(edges.x, min(edges.y, edges.z)));
}

// `view` points to where the surface is seen from.
fn probe_light_at(position: vec3f, normal: vec3f, view: vec3f, mirrored: vec3f) -> ProbeLight {
    var sum = ProbeLight();
    for (var level = 0u; level < PROBE_LEVELS; level++) {
        // Fades into the next grid at the edge of this one.
        let inside = inside_level(level, position);
        if inside <= 0.0 {
            continue;
        }
        let light = probe_level_light(level, position, normal, view, mirrored);
        let share = (1.0 - sum.known) * inside;
        sum.diffuse += share * light.diffuse;
        sum.mirrored += share * light.mirrored;
        sum.known += share * light.known;
        sum.ready |= light.ready;
        sum.waits |= light.waits;
        if sum.known > 0.99 {
            break;
        }
    }
    // The probes that see the surface may only wait for their turn. Those that were lit before them, but are
    // inside something solid or behind it, say nothing then: shadows would be black where a camera gets to
    // faster than the probes.
    sum.ready &= sum.known > 0.5 || !sum.waits || !uses(USE_SKY);
    // Beyond the probes there is only the even light of the sky. But where they can't see a
    // surface, the sky surely doesn't reach it either.
    let reached = inside_level(PROBE_LEVELS - 1u, position);
    let scale = reached / max(sum.known, 1e-6);
    sum.diffuse *= scale;
    sum.mirrored *= scale;
    if uses(USE_SKY) {
        sum.diffuse += (1.0 - reached) * sky_irradiance(normal);
        sum.mirrored += (1.0 - reached) * sky_irradiance(mirrored);
    }
    return sum;
}
