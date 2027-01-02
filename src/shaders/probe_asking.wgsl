// How much the picture depends on each probe, and on each of its directions. Comes after
// probe_trace.wgsl or probe_demand.wgsl.
//
// `probe_light_at` backwards: it goes through the same probes with the same weights, but adds to them
// instead of reading them. Only where some were never lit it differs: those are asked too, and coarser
// grids less.

const INNER = LIGHT_TILE - 2u;

@group(0) @binding(28) var<storage, read_write> demand: array<atomic<u32>>;

// Where the demand for light from a direction is.
fn demand_place(probe: u32, direction: vec3f) -> u32 {
    let place = (encode_direction(direction) * 0.5 + 0.5) * f32(INNER);
    let texel = min(vec2u(place), vec2u(INNER - 1u));
    return (probe * INNER + texel.y) * INNER + texel.x;
}

fn add_demand(place: u32, amount: f32) {
    // Rounded up or down at random, so that small amounts are right on average. Must match
    // probe_plan.wgsl.
    let value = min(amount * 4096.0, 1.0e6) + random();
    if value >= 1.0 {
        atomicAdd(&demand[place], u32(value));
    }
}

// `matte` and `mirror`: how much an error in the light changes the picture, squared.
fn ask_probes(
    position: vec3f, normal: vec3f, view: vec3f, mirrored: vec3f, matte: f32, mirror: f32,
) {
    let distance_size = textureDimensions(probe_distance);
    var left = 1.0;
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
        var weights: array<f32, 8>;
        var probes: array<u32, 8>;
        var total = 0.0;
        for (var i = 0u; i < 8u; i++) {
            let offset = vec3i(vec3u(i, i >> 1u, i >> 2u) & vec3u(1u));
            let cell = first + vec3i(near) + offset;
            let probe = probe_index(level, cell);
            probes[i] = probe;
            let state = probe_states[probe];
            let is_lit = state.w != 0 && all(state.xyz == cell);
            if is_lit && state.w < 0 {
                continue;
            }
            let probe_position = (vec3f(cell) + 0.5) * spacing;
            let to_surface = seen - probe_position;
            // One that was never lit is asked too, as if nothing were in between.
            var known = vec2f(1.0e9);
            if is_lit {
                known = textureSampleLevel(probe_distance, probe_sampler,
                    probe_place(probe, DISTANCE_TILE, distance_size, to_surface), 0.0).xy;
            }
            let facing = dot(normalize(probe_position - position), normal);
            let shares = mix(1.0 - (place - near), place - near, vec3f(offset));
            weights[i] = probe_weight(facing, length(to_surface), known, shares);
            total += weights[i];
        }
        let share = left * inside * saturate(total * 1.0e5);
        for (var i = 0u; i < 8u; i++) {
            let weight = share * weights[i] / max(total, 1e-12);
            if weight > 0.0 {
                add_demand(demand_place(probes[i], normal), weight * weight * matte);
                if mirror > 0.0 {
                    add_demand(demand_place(probes[i], mirrored), weight * weight * mirror);
                }
            }
        }
        left -= share;
        if left < 0.01 {
            break;
        }
    }
}
