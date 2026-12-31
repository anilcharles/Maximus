// Finds out how bright the picture is, and how much brighter or darker to show it, like a camera or
// an eye that gets used to the light.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
// How many places of the picture have about the same brightness, times 256.
@group(0) @binding(3) var<storage, read_write> counts: array<atomic<u32>, BINS>;
@group(0) @binding(4) var<storage, read_write> state: State;
// How much of the way to a brighter and to a darker picture it goes now.
@group(0) @binding(5) var<uniform> steps: vec4f;

struct State {
    // How many times to double the brightness.
    stops: f32,
    // 0 before the first picture.
    is_known: u32,
}

// Four for each doubling of the light, from 1/65536 to 65536.
const BINS = 128u;
const BINS_PER_STOP = 4.0;
const DARKEST = -16.0;
// Must match `PLACES` in exposure.rs.
const PLACES = vec2u(160u, 90u);

@compute @workgroup_size(8, 8)
fn count(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= PLACES) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(PLACES);
    let light = textureSampleLevel(picture, linear_sampler, uv, 0.0).rgb;
    let bright = dot(light, vec3f(0.2126, 0.7152, 0.0722));
    // Where nothing is seen, there is nothing to get used to. Also leaves out what isn't a number.
    if !(bright > 0.0 && bright < 1e9) {
        return;
    }
    let place = clamp((log2(bright) - DARKEST) * BINS_PER_STOP, 0.0, f32(BINS) - 1.001);
    // Shared between two, so that it doesn't jump from one to the next.
    let part = u32(fract(place) * 256.0);
    atomicAdd(&counts[u32(place)], 256u - part);
    atomicAdd(&counts[u32(place) + 1u], part);
}

@compute @workgroup_size(1)
fn settle() {
    var found: array<f32, BINS>;
    var total = 0.0;
    for (var i = 0u; i < BINS; i++) {
        found[i] = f32(atomicExchange(&counts[i], 0u));
        total += found[i];
    }
    if total <= 0.0 {
        return;
    }
    // Neither the darkest corners nor lamps and the sun say how bright a place is.
    let low = total * 0.4;
    let high = total * 0.95;
    var before = 0.0;
    var sum = 0.0;
    for (var i = 0u; i < BINS; i++) {
        let after = before + found[i];
        let counted = max(min(after, high) - max(before, low), 0.0);
        sum += counted * (f32(i) / BINS_PER_STOP + DARKEST);
        before = after;
    }
    let bright = sum / (high - low);
    // A night still looks darker than a day.
    let wanted = clamp((log2(0.18) - bright) * 0.8, -8.0, 6.0);
    let step = select(steps.y, steps.x, wanted > state.stops);
    state.stops = mix(state.stops, wanted, select(step, 1.0, state.is_known == 0u));
    state.is_known = 1u;
}
