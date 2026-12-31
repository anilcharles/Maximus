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
    // False if no probe nearby was ever lit.
    ready: bool,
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
            continue;
        }
        sum.ready = true;
        if state.w < 0 {
            continue;
        }
        let probe_position = (vec3f(cell) + 0.5) * spacing;

        // Probes behind the surface count less.
        let facing = dot(normalize(probe_position - position), normal) * 0.5 + 0.5;
        var weight = facing * facing + 0.05;

        // How likely it is that nothing is in between, by Chebyshev's inequality.
        let to_surface = seen - probe_position;
        let distance = length(to_surface);
        let known = textureSampleLevel(probe_distance, probe_sampler,
            probe_place(probe, DISTANCE_TILE, distance_size, to_surface), 0.0).xy;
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
        let shares = max(mix(1.0 - part, part, vec3f(offset)), vec3f(0.01));
        weight *= shares.x * shares.y * shares.z;
        // Again for probes that are far away too, but less.
        weight *= weight / (weight + 0.02);
        sum.diffuse += weight * textureSampleLevel(probe_light, probe_sampler,
            probe_place(probe, LIGHT_TILE, light_size, normal), 0.0).rgb;
        sum.mirrored += weight * textureSampleLevel(probe_light, probe_sampler,
            probe_place(probe, LIGHT_TILE, light_size, mirrored), 0.0).rgb;
        sum.known += weight;
    }
    // Hardly any probe sees the surface: rather ask a coarser grid.
    let known = saturate(sum.known * 1.0e5);
    let scale = known / max(sum.known, 1e-12);
    return ProbeLight(sum.diffuse * scale, sum.mirrored * scale, known, sum.ready);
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
        if sum.known > 0.99 {
            break;
        }
    }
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

// --- Demand: which probes, and which of their directions, the picture depends on.
// The adjoint of `probe_light_at`: it goes through the same probes with the same weights, but adds
// to them instead of reading them. Only for passes that bind `demand`.

const LIGHT_INNER = LIGHT_TILE - 2u;
const LIGHT_TEXELS = LIGHT_INNER * LIGHT_INNER;
const DEMAND_SCALE = 4096.0;

@group(0) @binding(28) var<storage, read_write> demand: array<atomic<u32>>;

fn direction_texel(direction: vec3f) -> u32 {
    let p = (encode_direction(direction) * 0.5 + 0.5) * f32(LIGHT_INNER);
    let texel = min(vec2u(p), vec2u(LIGHT_INNER - 1u));
    return texel.y * LIGHT_INNER + texel.x;
}

fn add_demand(probe: u32, texel: u32, amount: f32) {
    // Rounded up or down at random, so that small amounts are right on average.
    let value = min(amount * DEMAND_SCALE, 1.0e6) + random();
    if value >= 1.0 {
        atomicAdd(&demand[probe * LIGHT_TEXELS + texel], u32(value));
    }
}

// `matte` and `mirror`: how much an error in the light changes the picture, squared.
fn demand_probes(
    position: vec3f, normal: vec3f, view: vec3f, mirrored: vec3f, matte: f32, mirror: f32,
) {
    var left = 1.0;
    let texel = direction_texel(normal);
    let mirror_texel = direction_texel(mirrored);
    for (var level = 0u; level < PROBE_LEVELS; level++) {
        let inside = inside_level(level, position);
        if inside <= 0.0 {
            continue;
        }
        let spacing = frame.probe_levels[level].w;
        let first = vec3i(frame.probe_levels[level].xyz);
        let seen = position + (normal * 0.2 + view * 0.8) * 0.5 * spacing;
        let place = seen / spacing - 0.5 - vec3f(first);
        let near = floor(place);
        let part = place - near;
        let distance_size = textureDimensions(probe_distance);
        var weights: array<f32, 8>;
        var probes: array<u32, 8>;
        var total = 0.0;
        for (var i = 0u; i < 8u; i++) {
            let offset = vec3i(vec3u(i, i >> 1u, i >> 2u) & vec3u(1u));
            let cell = first + vec3i(near) + offset;
            let probe = probe_index(level, cell);
            probes[i] = probe;
            let state = probe_states[probe];
            let lit = state.w != 0 && all(state.xyz == cell);
            if lit && state.w < 0 {
                continue;
            }
            let probe_position = (vec3f(cell) + 0.5) * spacing;
            let facing = dot(normalize(probe_position - position), normal) * 0.5 + 0.5;
            var weight = facing * facing + 0.05;
            if lit {
                let to_surface = seen - probe_position;
                let distance = length(to_surface);
                let known = textureSampleLevel(probe_distance, probe_sampler,
                    probe_place(probe, DISTANCE_TILE, distance_size, to_surface), 0.0).xy;
                if distance > known.x {
                    let variance = abs(known.y - known.x * known.x);
                    let beyond = distance - known.x;
                    let chance = variance / (variance + beyond * beyond);
                    weight *= chance * chance * chance;
                }
            }
            if weight < 0.2 {
                weight *= weight * weight * 25.0;
            }
            let shares = max(mix(1.0 - part, part, vec3f(offset)), vec3f(0.01));
            weight *= shares.x * shares.y * shares.z;
            weight *= weight / (weight + 0.02);
            weights[i] = weight;
            total += weight;
        }
        let known = saturate(total * 1.0e5);
        let share = left * inside;
        for (var i = 0u; i < 8u; i++) {
            let weight = share * known * weights[i] / max(total, 1e-12);
            if weight > 0.0 {
                add_demand(probes[i], texel, weight * weight * matte);
                if mirror > 0.0 {
                    add_demand(probes[i], mirror_texel, weight * weight * mirror);
                }
            }
        }
        left -= share * known;
        if left < 0.01 {
            break;
        }
    }
}
