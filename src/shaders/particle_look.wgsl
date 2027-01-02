// What particles look like, for the engine and for the path tracer. For shaders that say
// `//#use particle_look` and have `particle_noise` and `particle_sampler`.

// Must match `Kind` in particle_settings.rs.
const SMOKE = 0u;
const DUST = 1u;
const SPARKS = 2u;
const FIRE = 3u;
const RAIN = 4u;
const SNOW = 5u;
// Only for drawing: a drop that has hit something.
const SPLASH = 6u;

// One piece of a particle as it is drawn. Must match `ITEM_SIZE` in particles.rs.
struct Item {
    position: vec3f,
    radius: f32,
    // The other end of what is drawn as a line.
    tail: vec3f,
    // How much it hides, before its shape.
    alpha: f32,
    // What comes from everywhere, and from the sun
    around: vec3f,
    // How far in front of the camera it is
    depth: f32,
    sun: vec3f,
    // In seconds
    age: f32,
    // The light of the fog before it, and how much shines through that
    fog: vec4f,
    seed: f32,
    // How much of its life is over
    part: f32,
    // The kind, and the emitter in the upper bits
    kind: u32,
    // Which one it is, for those that are equally far away
    id: u32,
}

fn is_line(kind: u32) -> bool {
    return kind == SPARKS || kind == RAIN;
}

fn wisps_at(item: Item, offset: vec3f, scale: f32) -> f32 {
    let place = offset * scale + vec3f(item.seed * 91.0, item.seed * 37.0 - item.age * 0.25,
        item.age * 0.35);
    return textureSampleLevel(particle_noise, particle_sampler, place / 4.0, 0.0).r;
}

struct Look {
    alpha: f32,
    // Light that it gives off. It is not hidden by `alpha`.
    glow: vec3f,
    wisps: f32,
}

// `offset` is from its middle, with its edge at a length of 1.
fn look_at_puff(item: Item, color: vec3f, offset: vec3f) -> Look {
    var look = Look(0.0, vec3f(0.0), 0.5);
    let ball = sqrt(max(1.0 - dot(offset, offset), 0.0));
    let kind = item.kind & 0xffu;
    if kind == SMOKE {
        look.wisps = wisps_at(item, offset, 1.8);
        look.alpha = saturate(
            item.alpha * ball * ball * smoothstep(0.25, 0.75, look.wisps + ball * 0.35 - 0.15) * 1.3);
    } else if kind == FIRE {
        // A tongue: taller than it is wide, and pointed at the top.
        let narrow = 1.45 + 0.75 * offset.y;
        let tongue = vec3f(offset.x * narrow, offset.y, offset.z * narrow);
        let round = sqrt(max(1.0 - dot(tongue, tongue), 0.0));
        // Flames are worn away from their edges, the older the more.
        look.wisps = wisps_at(item, offset * vec3f(1.0, 0.5, 1.0), 2.4);
        let worn = 0.44 + 0.45 * item.part;
        let heat = smoothstep(worn, worn + 0.28, look.wisps * 0.95 + round * 0.3) * round * item.alpha;
        // Like all that is hot, it turns from red to yellow the brighter it is. It hides what is behind it, so
        // that many flames together don't get brighter without end.
        let hot = heat * (1.0 - 0.8 * item.part);
        let brightest = max(color.r, max(color.g, max(color.b, 1e-4)));
        look.glow = brightest * pow(color / brightest, vec3f(1.5 - 0.75 * hot))
            * (0.15 + 2.5 * hot * hot * hot) * heat;
        look.alpha = heat * 0.5;
    } else if kind == SPLASH {
        // A crown of droplets
        let edge = length(offset.xy);
        look.alpha = item.alpha * smoothstep(0.55, 0.8, edge) * (1.0 - smoothstep(0.85, 1.0, edge));
    } else if kind == SNOW {
        look.alpha = item.alpha * smoothstep(0.0, 0.6, ball);
    } else {
        look.alpha = item.alpha * ball;
    }
    return look;
}

// The light of a spark: white hot at first, and nearly black in the end.
fn spark_glow(item: Item, color: vec3f) -> vec3f {
    let cooling = 1.0 - item.part;
    return mix(color, vec3f(1.0), 0.35 * cooling * cooling * cooling) * 30.0 * cooling * cooling;
}

// How bright the line of a spark is: brightest in its middle and at its front, and round at both ends.
// `along` goes from -1 at its end to 1 at its front.
fn spark_shape(item: Item, across: f32, along: f32) -> f32 {
    let wide = max(1.0 - across * across, 0.0);
    if item.seed > 0.0 {
        return wide;
    }
    let narrow = mix(0.35, 1.0, along * 0.5 + 0.5);
    let end = along * along * along * along;
    return max(1.0 - across * across / (narrow * narrow), 0.0) * (1.0 - end) * narrow;
}
