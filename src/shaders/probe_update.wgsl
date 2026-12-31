// Adds what the rays found to what the probes knew.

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
    weight: f32,
}

@group(0) @binding(1) var<storage, read> rays: array<Ray>;
@group(0) @binding(2) var<storage, read_write> states: array<vec4i>;
@group(0) @binding(3) var<storage, read_write> known: array<vec4f>;
@group(0) @binding(4) var output: texture_storage_2d<rgba16float, write>;

// Must match probe_trace.wgsl.
const TEXELS = 36u;
const RATE = PROBES * TEXELS;
const LIST = RATE + 2u * PROBES;
const WHERE = 1u;
const AIM = 2u;
const BOUNCES = 8u;
@group(0) @binding(5) var<storage, read> plan: array<f32>;

fn probe_in_turn(turn: u32) -> u32 {
    if (frame.probe_turn.w & WHERE) != 0u {
        return u32(max(plan[LIST + turn], 0.0));
    }
    return (frame.probe_turn.x + turn) * 2477u % PROBES;
}

fn is_unused(turn: u32) -> bool {
    return turn >= frame.probe_turn.y
        || ((frame.probe_turn.w & WHERE) != 0u && plan[LIST + turn] < 0.0);
}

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
    if (frame.probe_turn.w & WHERE) != 0u {
        // As many frames for every probe, however often it is lit.
        let most = clamp(f32(frame.probe_turn.z) * plan[RATE + probe], 3.0, 250.0);
        return min(abs(state.w), i32(most));
    }
    return min(abs(state.w), i32(frame.probe_turn.z));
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

fn save(probe: u32, texel: vec2u, tile: u32, value: vec3f, evidence: f32) {
    let index = (probe * tile + texel.y) * tile + texel.x;
    let share = evidence / f32(times_lit(probe) + 1);
    let mixed = mix(known[index].xyz, value, share);
    // How much what is found differs from what was known.
    let off = dot(value - known[index].xyz, vec3f(0.2126, 0.7152, 0.0722));
    known[index] = vec4f(mixed, mix(known[index].w, off * off, max(share, 0.1)));
    let corner = vec2u(probe % PROBE_COLUMNS, probe / PROBE_COLUMNS) * tile;
    textureStore(output, corner + texel, vec4f(mixed, 1.0));
}

@compute @workgroup_size(8, 8)
fn light(@builtin(global_invocation_id) id: vec3u) {
    let turn = id.y / LIGHT_TILE;
    if is_unused(turn) {
        return;
    }
    let texel = vec2u(id.x, id.y % LIGHT_TILE);
    let direction = texel_direction(texel, LIGHT_TILE);
    var sum = vec3f(0.0);
    var total = 0.0;
    for (var i = 0u; i < RAYS; i++) {
        let ray = &rays[turn * RAYS + i];
        let weight = max(dot((*ray).direction, direction), 0.0) * (*ray).weight;
        sum += weight * (*ray).light;
        total += weight;
    }
    save(probe_in_turn(turn), texel, LIGHT_TILE, sum / max(total, 1e-6) * PI, 1.0);
}

@compute @workgroup_size(8, 8)
fn distance_seen(@builtin(global_invocation_id) id: vec3u) {
    let turn = id.y / DISTANCE_TILE;
    if is_unused(turn) {
        return;
    }
    let texel = vec2u(id.x, id.y % DISTANCE_TILE);
    let direction = texel_direction(texel, DISTANCE_TILE);
    let probe = probe_in_turn(turn);
    // Further than the next probes makes no difference.
    let most = 2.0 * frame.probe_levels[probe / PROBES_PER_LEVEL].w;
    var sum = vec2f(0.0);
    var total = 0.0;
    var rays_near = 0.0;
    for (var i = 0u; i < RAYS; i++) {
        let ray = &rays[turn * RAYS + i];
        let weight = pow(max(dot((*ray).direction, direction), 0.0), 50.0) * (*ray).weight;
        rays_near += weight / (*ray).weight;
        let distance = min(abs((*ray).distance), most);
        sum += weight * vec2f(distance, distance * distance);
        total += weight;
    }
    // Directions that were hardly looked at teach little. Evenly spread rays give RAYS / 102.
    var evidence = 1.0;
    if (frame.probe_turn.w & AIM) != 0u && times_lit(probe) > 0 {
        evidence = saturate(rays_near / (f32(RAYS) / 102.0));
    }
    save(probe, texel, DISTANCE_TILE, vec3f(sum / max(total, 1e-6), 0.0), evidence);
}

// Has to come after the others, which ask how often the probe was lit before.
@compute @workgroup_size(64)
fn settle(@builtin(global_invocation_id) id: vec3u) {
    if is_unused(id.x) {
        return;
    }
    let probe = probe_in_turn(id.x);
    var inside = 0.0;
    var all_rays = 0.0;
    for (var i = 0u; i < RAYS; i++) {
        let weight = rays[id.x * RAYS + i].weight;
        all_rays += weight;
        inside += weight * f32(rays[id.x * RAYS + i].distance < 0.0);
    }
    let times = times_lit(probe) + 1;
    let usable = inside * 4.0 < all_rays;
    states[probe] = vec4i(probe_cell(probe).xyz, select(-times, times, usable));
}
