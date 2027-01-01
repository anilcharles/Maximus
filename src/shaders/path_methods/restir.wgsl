// Pixels share the bounced light that they find with each other and with the next sample, so that
// each of them knows many paths, but only follows one.
//
// From "ReSTIR GI: Path Resampling for Real-Time Path Tracing" (Ouyang et al., 2021). Light from the
// sun and lamps on what is seen is found by `lamplight`, which looks at every lamp.

const KEPT = 0u;
const SHARES = true;

// What each pixel knows, in two halves: one is read while the other one is written.
@group(0) @binding(28) var<storage, read_write> memory: array<vec4u>;

const NEIGHBORS = 3u;
const SKY = 0x80008000u;

struct Found {
    // Where the light comes from, or in which direction if it is the sky.
    place: vec3f,
    normal: vec3f,
    is_sky: bool,
    light: vec3f,
    weight: f32,
    // The surface that it was found for.
    depth: f32,
    own_normal: vec3f,
    // How many paths it stands for.
    count: u32,
}

// Three numbers that share an exponent, as in the texture format rgb9e5.
fn pack_light(light: vec3f) -> u32 {
    let c = clamp(light, vec3f(0.0), vec3f(65408.0));
    let most = max(c.r, max(c.g, c.b));
    var exponent = max(-16.0, floor(log2(max(most, 1e-10)))) + 16.0;
    var step = exp2(exponent - 24.0);
    if floor(most / step + 0.5) >= 512.0 {
        step *= 2.0;
        exponent += 1.0;
    }
    let v = vec3u(c / step + 0.5);
    return v.r | v.g << 9u | v.b << 18u | u32(exponent) << 27u;
}

fn unpack_light(packed: u32) -> vec3f {
    let v = vec3f(vec3u(packed, packed >> 9u, packed >> 18u) & vec3u(511u));
    return v * exp2(f32(packed >> 27u) - 24.0);
}

fn half_start(half: u32) -> u32 {
    return half * arrayLength(&memory) / 2u;
}

fn write_found(found: Found) {
    let width = u32(frame.size.x);
    let start = half_start(part.half) + (grid_place.y * width + grid_place.x) * 2u;
    let side = vec2u(saturate(encode_direction(found.own_normal) * 0.5 + 0.5) * 4095.0 + 0.5);
    let normal = select(pack2x16snorm(encode_direction(found.normal)), SKY, found.is_sky);
    memory[start] = vec4u(bitcast<vec3u>(found.place), normal);
    memory[start + 1u] = vec4u(pack_light(found.light), bitcast<u32>(found.weight),
        bitcast<u32>(found.depth), side.x | side.y << 12u | min(found.count, 255u) << 24u);
}

fn read_found(place: vec2u) -> Found {
    let width = u32(frame.size.x);
    let start = half_start(1u - part.half) + (place.y * width + place.x) * 2u;
    let a = memory[start];
    let b = memory[start + 1u];
    var found: Found;
    found.place = bitcast<vec3f>(a.xyz);
    found.is_sky = a.w == SKY;
    found.normal = decode_direction(unpack2x16snorm(a.w));
    found.light = unpack_light(b.x);
    found.weight = bitcast<f32>(b.y);
    found.depth = bitcast<f32>(b.z);
    let side = vec2f(vec2u(b.w, b.w >> 12u) & vec2u(4095u)) / 4095.0;
    found.own_normal = decode_direction(side * 2.0 - 1.0);
    found.count = b.w >> 24u;
    return found;
}

fn share_nothing() {
    write_found(Found());
}

fn prepare(hit: Hit, bounces: u32) {}

fn known_light(hit: Hit, bounces: u32, density: f32) -> vec4f {
    return vec4f(0.0);
}

fn learn(light: vec3f, count: u32) {}

fn towards(found: Found, position: vec3f) -> vec3f {
    if found.is_sky {
        return found.place;
    }
    return normalize(found.place - position);
}

// How bright the surface would be with this light.
fn worth(hit: Hit, found: Found) -> f32 {
    let direction = towards(found, hit.surface.position);
    if !can_leave(hit, direction) {
        return 0.0;
    }
    return dot(reflected(hit, direction) * found.light, vec3f(0.2126, 0.7152, 0.0722));
}

// If a surface can use what its neighbors found.
fn shares(hit: Hit) -> bool {
    let surface = hit.surface;
    return sharpest_roughness(surface) >= 0.25 && surface.translucent == 0.0
        && surface.scatter == 0.0;
}

// `light` is what the path found that `own` started.
fn shared_light(hit: Hit, own: Bounce, light: vec3f) -> Shared {
    let surface = hit.surface;
    var out: Shared;
    // Mirrors show each pixel something else.
    if !shares(hit) {
        share_nothing();
        out.light = own.weight * light;
        out.direction = own.direction;
        return out;
    }
    var chosen: Found;
    var chosen_worth = 0.0;
    var sum = 0.0;
    var count = 1.0;
    var is_own = true;
    if own.density > 0.0 && any(light > vec3f(0.0)) {
        chosen = Found(second_place, second_normal, second_is_sky, light, 0.0, 0.0, vec3f(0.0), 0u);
        chosen_worth = worth(hit, chosen);
        sum = chosen_worth / own.density;
    }
    let limits = vec2i(ceil(frame.size.xy / f32(max(part.previous_block, 1u))));
    let before = part.previous * vec4f(surface.position, 1.0);
    if part.previous_block > 0u && part.reuse > 0u && before.w > 0.0 {
        let uv = before.xy / before.w * vec2f(0.5, -0.5) + 0.5;
        let middle = uv * frame.size.xy / f32(part.previous_block);
        let reach = max(frame.size.y * 0.04 / f32(part.previous_block), 2.0);
        for (var i = 0u; i <= NEIGHBORS; i++) {
            var place = middle;
            if i > 0u {
                let u = random2();
                let angle = u.y * 2.0 * PI;
                place += vec2f(cos(angle), sin(angle)) * (sqrt(u.x) * reach);
            }
            let cell = vec2i(floor(place));
            if any(cell < vec2i(0)) || any(cell >= limits) {
                continue;
            }
            let other = read_found(vec2u(cell));
            if other.count == 0u || dot(other.own_normal, surface.normal) < 0.9 {
                continue;
            }
            // Where the other pixel's surface is.
            let seen = (vec2f(cell) + 0.5) * f32(part.previous_block) * frame.size.zw;
            let far = part.previous_inverse
                * vec4f(seen.x * 2.0 - 1.0, 1.0 - seen.y * 2.0, other.depth, 1.0);
            let there = far.xyz / far.w;
            let away = there - surface.position;
            if abs(dot(away, surface.normal)) > 0.02 * hit.distance {
                continue;
            }
            // The same light looks larger from close by.
            var change = 1.0;
            if !other.is_sky {
                let from_here = surface.position - other.place;
                let from_there = there - other.place;
                let here2 = dot(from_here, from_here);
                let there2 = dot(from_there, from_there);
                change = abs(dot(other.normal, from_here)) * there2 * sqrt(there2)
                    / max(abs(dot(other.normal, from_there)) * here2 * sqrt(here2), 1e-12);
                if !(change > 0.1 && change < 10.0) {
                    continue;
                }
            }
            let paths = f32(min(other.count, part.reuse));
            count += paths;
            let value = worth(hit, other);
            let share = value * other.weight * paths * change;
            if !(share > 0.0) {
                continue;
            }
            sum += share;
            if random() * sum < share {
                chosen = other;
                chosen_worth = value;
                is_own = false;
            }
        }
    }
    out.direction = own.direction;
    if chosen_worth > 0.0 {
        chosen.weight = sum / (count * chosen_worth);
        out.direction = towards(chosen, surface.position);
        if !is_own {
            // Something could be in between here.
            let origin = leave(hit, out.direction);
            let distance = select(length(chosen.place - origin) * 0.999, 1.0e5, chosen.is_sky);
            if blocked(origin, out.direction, distance) {
                chosen.weight = 0.0;
            }
        }
        out.light = reflected(hit, out.direction) * chosen.light * chosen.weight;
    }
    let clip = frame.view_projection * vec4f(surface.position, 1.0);
    chosen.depth = clip.z / clip.w;
    chosen.own_normal = surface.normal;
    chosen.count = u32(min(count, 255.0));
    write_found(chosen);
    return out;
}
