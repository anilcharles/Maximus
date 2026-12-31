// Chooses the probes to light, so that the error of the picture gets as small as it can with these
// rays. How it was found and measured: docs/research/demand-driven-light-probes.pdf.

// Must match probes.rs and probes.wgsl.
const PROBE_COUNT = vec3i(16, 8, 16);
const PROBES_PER_LEVEL = 2048u;
const PROBES = PROBES_PER_LEVEL * PROBE_LEVELS;
const INNER = 6u;
const TEXELS = 36u;
const MOST_CHOSEN = 512u;

// Places in `plan`. The first is what is asked of each probe in each direction, on average. Must match
// probe_choice.wgsl.
// How often each probe should be lit, from 0 to 1 for every frame.
const RATE = PROBES * TEXELS;
// How much of a turn it has waited for.
const CREDIT = RATE + PROBES;
// The probes that are lit in this frame, or less than 0 for none.
const LIST = CREDIT + PROBES;

@group(0) @binding(28) var<storage, read_write> demand: array<atomic<u32>>;
@group(0) @binding(29) var<storage, read_write> plan: array<f32>;
@group(0) @binding(3) var<storage, read_write> states: array<vec4i>;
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
    let state = states[probe];
    let lit = all(state.xyz == probe_cell(probe).xyz) && state.w != 0;
    if frame.probe_turn.w == 1u {
        // After an edit, also what isn't lit now has to be forgotten soon once it is needed.
        let most = i32(max(f32(frame.probe_turn.z) * plan[RATE + probe], 1.0));
        states[probe].w = clamp(state.w, -most, most);
    }
    var sum = 0.0;
    for (var i = 0u; i < TEXELS; i++) {
        let at = probe * TEXELS + i;
        let new_demand = f32(atomicExchange(&demand[at], 0u)) / 4096.0;
        plan[at] = mix(plan[at], new_demand, 0.1);
        var variance = 1.0;
        if lit {
            let texel = vec2u(i % INNER, i / INNER) + 1u;
            variance = known[(probe * 8u + texel.y) * 8u + texel.x].w;
        }
        sum += plan[at] * variance;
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
    for (var i = me; i < MOST_CHOSEN; i += HANDS) {
        if i >= count {
            plan[LIST + i] = -1.0;
        }
    }
}

