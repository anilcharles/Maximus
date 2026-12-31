//#use rays
//#use probes
// Follows rays from some of the probes to see how much light comes from where they hit. What the
// probes knew before lights that place too, so light bounces once more with every turn.

// Must match probes.rs.
const RAYS = 64u;

struct Ray {
    direction: vec3f,
    // Less than 0 if the ray started inside something solid.
    distance: f32,
    light: vec3f,
    // How rare its direction is, against rays evenly to all sides.
    weight: f32,
}

@group(0) @binding(8) var<storage, read_write> rays: array<Ray>;

// Must match probe_update.wgsl.
const TEXELS = 36u;
const RATE = PROBES * TEXELS;
const LIST = RATE + 2u * PROBES;
const AIMED = LIST + 512u;
const WHERE = 1u;
const AIM = 2u;
const BOUNCES = 8u;
@group(0) @binding(29) var<storage, read> plan: array<f32>;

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

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if is_unused(id.y) {
        return;
    }
    let probe = probe_in_turn(id.y);
    let cell = probe_cell(probe);
    let origin = (vec3f(cell.xyz) + 0.5) * frame.probe_levels[cell.w].w;

    // Evenly around the probe, turned to a different side every time.
    seed_random(vec2u(probe, 0u), frame.number);
    let spread = random2();
    let turned = random();
    let up = 1.0 - 2.0 * spread.x;
    let angle = spread.y * 2.0 * PI;
    let side = sqrt(max(1.0 - up * up, 0.0));
    let around = basis(vec3f(side * cos(angle), side * sin(angle), up));
    let height = 1.0 - (2.0 * f32(id.x) + 1.0) / f32(RAYS);
    let radius = sqrt(1.0 - height * height);
    let step = f32(id.x) * 2.39996323 + turned * 2.0 * PI;
    var direction = around * vec3f(radius * cos(step), radius * sin(step), height);
    var rarity = 1.0;
    if (frame.probe_turn.w & AIM) != 0u {
        let at = AIMED + (id.y * RAYS + id.x) * 3u;
        direction = decode_direction(vec2f(plan[at], plan[at + 1u]));
        rarity = plan[at + 2u];
    }
    seed_random(vec2u(probe, id.x + 1u), frame.number);

    var ray: Ray;
    ray.direction = direction;
    ray.distance = 1.0e5;
    ray.weight = rarity;
    var hit: Hit;
    if !trace(origin, direction, NOT_GLOWING, &hit) {
        if uses(USE_SKY) {
            ray.light = sky(direction);
        }
    } else if hit.inside {
        ray.distance = -hit.distance;
    } else {
        ray.distance = hit.distance;
        ray.light += hit.glow;
        // As if everything were matte: a mirrored lamp is too rare to be found evenly.
        hit.surface.roughness = 1.0;
        hit.surface.metallic = 0.0;
        if uses(USE_SUN) {
            ray.light += sunlight(hit);
        }
        if uses(USE_LIGHTS) {
            ray.light += lamplight(hit);
        }
        let around_hit = probe_light_at(
            hit.surface.position, hit.surface.normal, -direction, hit.surface.normal);
        ray.light += around_hit.diffuse * hit.surface.color / PI;
        if (frame.probe_turn.w & BOUNCES) != 0u {
            // What the picture asks of this probe, it asks of the probes around the hit.
            var asked = 0.0;
            for (var k = 0u; k < TEXELS; k++) {
                let place = vec2f(vec2u(k % 6u, k / 6u)) + 0.5;
                let side = decode_direction(place / 6.0 * 2.0 - 1.0);
                asked += plan[probe * TEXELS + k] * max(dot(side, direction), 0.0);
            }
            let albedo = dot(hit.surface.color, vec3f(0.2126, 0.7152, 0.0722));
            let amount = asked * albedo * albedo / PI * 4.0 * PI * rarity / f32(RAYS)
                / max(plan[RATE + probe], 0.001);
            demand_probes(hit.surface.position, hit.surface.normal, -direction,
                hit.surface.normal, amount, 0.0);
        }
    }
    rays[id.y * RAYS + id.x] = ray;
}
