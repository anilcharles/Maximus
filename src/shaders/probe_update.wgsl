// Adds what the rays found to what the probes knew. Which probes these are is in probe_turns.wgsl, or in
// probe_choice.wgsl.

// Must match probes.rs and probes.wgsl.
const PROBE_COUNT = vec3i(16, 8, 16);
const PROBES_PER_LEVEL = 2048u;
const PROBES = PROBES_PER_LEVEL * PROBE_LEVELS;
const PROBE_COLUMNS = 128u;
const LIGHT_TILE = 8u;
const DISTANCE_TILE = 16u;
const RAYS = 64u;

// Must match probe_trace.wgsl.
struct Ray {
    direction: vec3f,
    distance: f32,
    light: vec3f,
}

@group(0) @binding(1) var<storage, read> rays: array<Ray>;
@group(0) @binding(2) var<storage, read_write> states: array<vec4i>;
// xyz: what the probe knows. w: how much of it is noise, the variance of its brightness.
@group(0) @binding(3) var<storage, read_write> known: array<vec4f>;
@group(0) @binding(4) var output: texture_storage_2d<rgba16float, write>;

fn probe_cell(probe: u32) -> vec4i {
    let level = probe / PROBES_PER_LEVEL;
    let slot = vec3i(vec3u(probe, probe / 128u, probe / 16u) & vec3u(15u, 15u, 7u)).xzy;
    let first = vec3i(frame.probe_levels[level].xyz);
    return vec4i(first + ((slot - first) & (PROBE_COUNT - 1)), i32(level));
}

// How many times a probe was lit where it is now.
fn times_lit(probe: u32) -> i32 {
    let state = states[probe];
    if any(state.xyz != probe_cell(probe).xyz) {
        return 0;
    }
    return min(abs(state.w), most_times(probe));
}

// The direction of a texel. The edge of a tile repeats what is on the other side of the
// directions' square, so that it can be read smoothly.
fn texel_direction(texel: vec2u, tile: u32) -> vec3f {
    let inner = i32(tile) - 2;
    var place = vec2i(texel) - 1;
    if place.x < 0 || place.x >= inner {
        place = vec2i(clamp(place.x, 0, inner - 1), inner - 1 - place.y);
    }
    if place.y < 0 || place.y >= inner {
        place = vec2i(inner - 1 - place.x, clamp(place.y, 0, inner - 1));
    }
    return decode_direction((vec2f(place) + 0.5) / f32(inner) * 2.0 - 1.0);
}

fn save(probe: u32, texel: vec2u, tile: u32, value: vec3f) {
    let index = (probe * tile + texel.y) * tile + texel.x;
    let share = 1.0 / f32(times_lit(probe) + 1);
    if !is_finite(known[index].xyz) || !is_finite(vec3f(known[index].w)) {
        // Mixing would keep what is no number forever, whatever its share is.
        known[index] = vec4f(value, 0.0);
    }
    let mixed = mix(known[index].xyz, value, share);
    let off = dot(value - known[index].xyz, vec3f(0.2126, 0.7152, 0.0722));
    known[index] = vec4f(mixed, mix(known[index].w, off * off, max(share, 0.1)));
    let corner = vec2u(probe % PROBE_COLUMNS, probe / PROBE_COLUMNS) * tile;
    textureStore(output, corner + texel, vec4f(mixed, 1.0));
}

@compute @workgroup_size(8, 8)
fn light(@builtin(global_invocation_id) id: vec3u) {
    let turn = id.y / LIGHT_TILE;
    let probe = probe_in_turn(turn);
    if probe == NO_PROBE {
        return;
    }
    let texel = vec2u(id.x, id.y % LIGHT_TILE);
    let direction = texel_direction(texel, LIGHT_TILE);
    var sum = vec3f(0.0);
    var total = 0.0;
    for (var i = 0u; i < RAYS; i++) {
        let ray = &rays[turn * RAYS + i];
        let weight = max(dot((*ray).direction, direction), 0.0);
        sum += weight * (*ray).light;
        total += weight;
    }
    save(probe, texel, LIGHT_TILE, sum / max(total, 1e-6) * PI);
}

@compute @workgroup_size(8, 8)
fn distance_seen(@builtin(global_invocation_id) id: vec3u) {
    let turn = id.y / DISTANCE_TILE;
    let probe = probe_in_turn(turn);
    if probe == NO_PROBE {
        return;
    }
    let texel = vec2u(id.x, id.y % DISTANCE_TILE);
    let direction = texel_direction(texel, DISTANCE_TILE);
    // Further than the next probes makes no difference.
    let most = 2.0 * frame.probe_levels[probe / PROBES_PER_LEVEL].w;
    var sum = vec2f(0.0);
    var total = 0.0;
    for (var i = 0u; i < RAYS; i++) {
        let ray = &rays[turn * RAYS + i];
        let weight = pow(max(dot((*ray).direction, direction), 0.0), 50.0);
        let distance = min(abs((*ray).distance), most);
        sum += weight * vec2f(distance, distance * distance);
        total += weight;
    }
    save(probe, texel, DISTANCE_TILE, vec3f(sum / max(total, 1e-6), 0.0));
}

// Has to come after the others, which ask how often the probe was lit before.
@compute @workgroup_size(64)
fn settle(@builtin(global_invocation_id) id: vec3u) {
    let probe = probe_in_turn(id.x);
    if probe == NO_PROBE {
        return;
    }
    var inside = 0u;
    for (var i = 0u; i < RAYS; i++) {
        inside += u32(rays[id.x * RAYS + i].distance < 0.0);
    }
    let times = times_lit(probe) + 1;
    let usable = inside * 4u < RAYS;
    states[probe] = vec4i(probe_cell(probe).xyz, select(-times, times, usable));
}
