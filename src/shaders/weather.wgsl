// What rain and snow do to surfaces: wet ground is darker and shines, water gathers in puddles, and snow lies
// on what faces up. `frame.weather` says how much there is of each. See weather.rs.

// How large puddles are, in meters.
const PUDDLE_SIZE = 2.6;
const SNOW_COLOR = vec3f(0.84, 0.88, 0.93);

struct Weathered {
    normal: vec3f,
    color: vec3f,
    roughness: f32,
    metallic: f32,
    // How much of it is below snow.
    snow: f32,
}

// From 0 to 1, different for every whole number.
fn weather_chance(at: vec2i) -> vec3f {
    var n = vec3u(vec2u(at), u32(at.x) ^ (u32(at.y) << 16u)) * vec3u(1597334673u, 3812015801u, 2798796415u);
    n = (n.x ^ n.y ^ n.z) * vec3u(1597334673u, 3812015801u, 2798796415u);
    return vec3f(n >> vec3u(8u)) / 16777215.0;
}

// Soft hills from 0 to 1, about one for each unit.
fn weather_hills(at: vec2f) -> f32 {
    let low = vec2i(floor(at));
    let part = smoothstep(vec2f(0.0), vec2f(1.0), fract(at));
    return mix(
        mix(weather_chance(low).x, weather_chance(low + vec2i(1, 0)).x, part.x),
        mix(weather_chance(low + vec2i(0, 1)).x, weather_chance(low + vec2i(1, 1)).x, part.x), part.y);
}

fn weather_noise(at: vec2f) -> f32 {
    return (weather_hills(at) * 4.0 + weather_hills(at * 2.3 + 17.0) * 2.0
        + weather_hills(at * 5.1 + 41.0)) / 7.0;
}

// How rings from drops tilt the water.
fn rings(place: vec2f, drops: f32) -> vec2f {
    var slope = vec2f(0.0);
    for (var layer = 0; layer < 2; layer++) {
        let at = place / 0.22 + f32(layer) * 0.5;
        let cell = vec2i(floor(at));
        let own = weather_chance(cell + layer * 977);
        let turn = frame.jitter.z * 1.4 + own.z;
        // Another place for each drop, and not always one.
        let chance = weather_chance(cell + vec2i(i32(floor(turn)) * 131, layer * 577));
        let away = fract(at) - (0.3 + 0.4 * chance.xy);
        let far = length(away);
        let age = fract(turn);
        let ring = (far - age * 0.42) * 16.0;
        let high = exp(-ring * ring * 0.35) * (1.0 - age) * smoothstep(0.5, 0.35, far)
            * step(chance.z, drops);
        slope += away / max(far, 1e-3) * sin(ring * 1.8) * high * 0.3;
    }
    return slope;
}

// `open` is how much of it lies below the sky, without anything above. What `moves` has no puddles, and even
// snow, because patterns would slide over it.
fn weathered(
    position: vec3f, normal: vec3f, color: vec3f, roughness: f32, metallic: f32, open: f32, moves: bool,
) -> Weathered {
    var out = Weathered(normal, color, roughness, metallic, 0.0);
    let wet = frame.weather.x * open * smoothstep(-0.35, 0.35, normal.y);
    if wet > 0.0 {
        // Water fills the pores of rough things, and light gets lost in there.
        let pores = smoothstep(0.25, 0.75, roughness) * (1.0 - metallic);
        out.color = pow(max(color, vec3f(0.0)), vec3f(1.0 + 0.55 * wet * pores)) * (1.0 - 0.25 * wet * pores);
        out.roughness = mix(roughness, min(roughness, 0.12 + 0.35 * roughness), wet);
        // It gathers where the ground is level.
        let level = smoothstep(0.96, 0.995, normal.y);
        let deep = weather_noise(position.xz / PUDDLE_SIZE) - 1.0 + 0.62 * wet;
        let puddle = select(smoothstep(0.0, 0.07, deep) * level, 0.0, moves);
        if puddle > 0.0 {
            let away = distance(position, frame.camera_position.xyz);
            var slope = vec2f(0.0);
            if frame.weather.z > 0.0 && away < 12.0 {
                slope = rings(position.xz, frame.weather.z) * smoothstep(12.0, 3.0, away);
            }
            out.normal = normalize(mix(normal, normalize(vec3f(-slope.x, 1.0, -slope.y)), puddle));
            out.color *= 1.0 - 0.35 * puddle;
            out.roughness = mix(out.roughness, 0.03, puddle);
            out.metallic *= 1.0 - puddle;
        }
    }
    let snow = frame.weather.y * open;
    if snow > 0.0 {
        let place = position.xz + position.y * 0.37;
        let uneven = select(
            weather_noise(place * 1.7) * 0.6 + weather_noise(place * 11.0) * 0.4 - 0.5, 0.0, moves);
        let rough = select(
            vec2f(weather_noise(place * 23.0), weather_noise(place * 23.0 + 91.0)) - 0.5, vec2f(0.0), moves);
        // First on what is level, then on slopes.
        let least = mix(1.15, 0.3, sqrt(snow));
        out.snow = smoothstep(least, least + 0.22, normal.y + uneven * mix(0.9, 0.35, snow));
        let soft = normalize(normal + vec3f(0.0, 0.7, 0.0)
            + vec3f(rough.x, 0.0, rough.y) * 0.35);
        out.normal = normalize(mix(out.normal, soft, out.snow * 0.8));
        out.color = mix(out.color, SNOW_COLOR, out.snow);
        out.roughness = mix(out.roughness, 0.75, out.snow);
        out.metallic *= 1.0 - out.snow;
    }
    return out;
}
