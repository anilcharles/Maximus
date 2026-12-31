// Spends the rays where they lower the error of the picture most.

const PROBE_COUNT = vec3i(16, 8, 16);
const PROBES_PER_LEVEL = 2048u;
const PROBES = PROBES_PER_LEVEL * PROBE_LEVELS;
const INNER = 6u;
const TEXELS = 36u;
const NOISE = 4u;
const SAME = 16u;
// Places in `plan`. Must match probes.rs, probe_trace.wgsl and probe_update.wgsl.
const RATE = PROBES * TEXELS;
const CREDIT = RATE + PROBES;
const LIST = CREDIT + PROBES;
const AIMED = LIST + 512u;

@group(0) @binding(1) var<storage, read_write> demand: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> plan: array<f32>;
@group(0) @binding(3) var<storage, read> states: array<vec4i>;
@group(0) @binding(4) var<storage, read> known: array<vec4f>;

fn probe_cell(probe: u32) -> vec4i {
    let level = probe / PROBES_PER_LEVEL;
    let slot = vec3i(vec3u(probe, probe / 128u, probe / 16u) & vec3u(15u, 15u, 7u)).xzy;
    let first = vec3i(frame.probe_levels[level].xyz);
    return vec4i(first + ((slot - first) & (PROBE_COUNT - 1)), i32(level));
}

// Takes in what the last frame asked for. The best number of rays for a probe is in proportion to
// the square root of demand x variance (Neyman, 1934).
@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) id: vec3u) {
    let probe = id.x;
    if probe >= PROBES {
        return;
    }
    let lit = all(states[probe].xyz == probe_cell(probe).xyz) && states[probe].w != 0;
    var sum = 0.0;
    for (var i = 0u; i < TEXELS; i++) {
        let at = probe * TEXELS + i;
        let new_demand = f32(atomicExchange(&demand[at], 0u)) / 4096.0;
        plan[at] = mix(plan[at], new_demand, 0.1);
        var variance = 1.0;
        if (frame.probe_turn.w & NOISE) != 0u && lit {
            let texel = vec2u(i % INNER, i / INNER) + 1u;
            variance = known[(probe * 8u + texel.y) * 8u + texel.x].w;
        }
        sum += plan[at] * variance;
    }
    if (frame.probe_turn.w & SAME) != 0u {
        // Only whether it is used at all, as others do. For comparison.
        sum = f32(sum > 1e-6);
    }
    // Less than 0: wanted, but never lit.
    plan[RATE + probe] = select(-1.0, 1.0, lit) * sqrt(sum);
}

const HANDS = 256u;
const STEPS = PROBES / HANDS;
var<workgroup> parts: array<vec2f, HANDS>;
var<workgroup> whole: vec2f;
var<workgroup> chosen: atomic<u32>;

// Adds up what all invocations of the group have.
fn sum_of_all(mine: vec2f, me: u32) -> vec2f {
    parts[me] = mine;
    workgroupBarrier();
    for (var gap = HANDS / 4u; gap > 0u; gap /= 4u) {
        if me < gap {
            parts[me] += parts[me + gap] + parts[me + 2u * gap] + parts[me + 3u * gap];
        }
        workgroupBarrier();
    }
    if me == 0u {
        whole = parts[0];
    }
    return workgroupUniformLoad(&whole);
}

// One group of many invocations, which each take a part of the probes.
@compute @workgroup_size(HANDS)
fn choose(@builtin(local_invocation_index) me: u32) {
    let budget = f32(frame.probe_turn.y);
    // A few for all, so that nothing is forgotten.
    let least = 0.1 * budget / f32(PROBES);
    var wishes: array<f32, STEPS>;
    let start = pcg(frame.number) % PROBES;
    var mine = vec2f(0.0);
    for (var n = 0u; n < STEPS; n++) {
        let wish = plan[RATE + (start + n * HANDS + me) % PROBES];
        wishes[n] = wish;
        mine += vec2f(f32(wish < -1e-6), max(wish, 0.0));
    }
    let asked = sum_of_all(mine, me);
    let fresh_rate = min(1.0, 0.5 * budget / max(asked.x, 1.0));
    let rest = 0.9 * budget - asked.x * fresh_rate;
    // What is over 1 goes to the others.
    var scale = rest / max(asked.y, 1e-12);
    for (var round = 0u; round < 4u; round++) {
        // How many are full, and what the others wish for.
        mine = vec2f(0.0);
        for (var n = 0u; n < STEPS; n++) {
            let wish = max(wishes[n], 0.0);
            if wish * scale >= 1.0 { mine.x += 1.0; } else { mine.y += wish; }
        }
        let now = sum_of_all(mine, me);
        scale = max(rest - now.x, 0.0) / max(now.y, 1e-12);
    }
    for (var n = 0u; n < STEPS; n++) {
        let i = (start + n * HANDS + me) % PROBES;
        var rate = fresh_rate;
        if wishes[n] >= -1e-6 {
            rate = max(wishes[n], 0.0) * scale;
        }
        rate = min(1.0, rate + least);
        plan[RATE + i] = rate;
        var credit = plan[CREDIT + i] + rate;
        if credit >= 1.0 {
            let place = atomicAdd(&chosen, 1u);
            if place < frame.probe_turn.y {
                plan[LIST + place] = f32(i);
                credit -= 1.0;
            }
        }
        plan[CREDIT + i] = min(credit, 2.0);
    }
    workgroupBarrier();
    let count = atomicLoad(&chosen);
    for (var i = me; i < 512u; i += HANDS) {
        if i >= count {
            plan[LIST + i] = -1.0;
        }
    }
}

fn texel_direction(texel: u32) -> vec3f {
    let place = vec2f(vec2u(texel % INNER, texel / INNER)) + 0.5;
    return decode_direction(place / f32(INNER) * 2.0 - 1.0);
}

const RAYS = 64u;
const CANDIDATES = 256u;
// The part of the chance that every direction gets, whatever the picture asks for.
const EVEN = 0.3;

// Chooses the directions of the rays: evenly spread candidates, of which those that the picture
// needs are taken more often.
@compute @workgroup_size(8)
fn aim(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= frame.probe_turn.y || plan[LIST + id.x] < 0.0 {
        return;
    }
    let probe = u32(plan[LIST + id.x]);
    seed_random(vec2u(probe, 0u), frame.number);
    let spread = random2();
    let turned = random();
    let shift = random();
    let up = 1.0 - 2.0 * spread.x;
    let angle = spread.y * 2.0 * PI;
    let side = sqrt(max(1.0 - up * up, 0.0));
    let around = basis(vec3f(side * cos(angle), side * sin(angle), up));
    var directions: array<vec3f, CANDIDATES>;
    var chances: array<f32, CANDIDATES>;
    var total = 0.0;
    for (var c = 0u; c < CANDIDATES; c++) {
        let height = 1.0 - (2.0 * f32(c) + 1.0) / f32(CANDIDATES);
        let radius = sqrt(1.0 - height * height);
        let step = f32(c) * 2.39996323 + turned * 2.0 * PI;
        directions[c] = around * vec3f(radius * cos(step), radius * sin(step), height);
        var sum = 1e-12;
        for (var k = 0u; k < TEXELS; k++) {
            let cosine = max(dot(directions[c], texel_direction(k)), 0.0);
            sum += plan[probe * TEXELS + k] * cosine * cosine;
        }
        chances[c] = sqrt(sum);
        total += chances[c];
    }
    var c = 0u;
    var chance = EVEN / f32(CANDIDATES) + (1.0 - EVEN) * chances[0] / total;
    var so_far = chance;
    for (var i = 0u; i < RAYS; i++) {
        let u = (f32(i) + shift) / f32(RAYS);
        while so_far <= u && c < CANDIDATES - 1u {
            c++;
            chance = EVEN / f32(CANDIDATES) + (1.0 - EVEN) * chances[c] / total;
            so_far += chance;
        }
        let at = AIMED + (id.x * RAYS + i) * 3u;
        let place = encode_direction(directions[c]);
        plan[at] = place.x;
        plan[at + 1u] = place.y;
        plan[at + 2u] = 1.0 / (f32(CANDIDATES) * chance);
    }
}
