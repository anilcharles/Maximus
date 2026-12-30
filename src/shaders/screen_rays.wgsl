// Follows rays across the depth of the picture, for every second pixel. See screen_light.rs.

@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var motion_texture: texture_2d<f32>;
// The lit picture of the frame before.
@group(0) @binding(4) var lit: texture_2d<f32>;
@group(0) @binding(5) var lit_sampler: sampler;
// rgb: the light that was found, a: how much of it is known
// Both are sums, so that the average is rgb / a.
@group(0) @binding(6) var output: texture_storage_2d<rgba16float, write>;

const RAYS = 2u;
const STEPS = 16u;
// How far a ray goes, in meters.
const REACH = 50.0;
// One very bright pixel would make spots that stay for many frames.
const BRIGHTEST = 20.0;

// How much a guess counts, compared to what a ray found.
const GUESS = 0.05;

struct Found {
    light: vec3f,
    known: bool,
}

fn screen_uv(clip: vec4f) -> vec2f {
    return clip.xy / clip.w * vec2f(0.5, -0.5) + 0.5;
}

fn lit_before(uv: vec2f) -> vec3f {
    let light = textureSampleLevel(lit, lit_sampler, uv, 0.0).rgb;
    let brightest = max(light.r, max(light.g, light.b));
    return light * min(1.0, BRIGHTEST / max(brightest, 1e-4));
}

fn look(start: vec3f, direction: vec3f, shift: f32) -> Found {
    let from_clip = frame.view_projection * vec4f(start, 1.0);
    var to_clip = frame.view_projection * vec4f(start + direction * REACH, 1.0);
    // `w` is the distance in front of the camera, which a ray must not pass.
    let least = frame.slopes.z * 2.0;
    if to_clip.w < least {
        let part = (from_clip.w - least) / (from_clip.w - to_clip.w);
        to_clip = mix(from_clip, to_clip, part);
    }
    let size = vec2i(frame.size.xy);
    let from_uv = screen_uv(from_clip);
    let across = screen_uv(to_clip) - from_uv;
    // Stop at the edge of the picture.
    let edge = select((vec2f(0.0) - from_uv) / across, (1.0 - from_uv) / across, across > vec2f(0.0));
    let end = min(1.0, min(select(edge.x, 1.0, across.x == 0.0), select(edge.y, 1.0, across.y == 0.0)));
    // Depth is 1 / distance, which changes evenly across the picture.
    let from_depth = from_clip.z / from_clip.w;
    let depth_change = to_clip.z / to_clip.w - from_depth;
    let start_pixel = vec2i(from_uv * frame.size.xy);
    var before = view_distance(from_depth);
    for (var i = 0u; i < STEPS; i++) {
        // Look closer together near the start.
        let part = (f32(i) + shift) / f32(STEPS);
        let t = part * part * end;
        let uv = from_uv + across * t;
        let pixel = clamp(vec2i(uv * frame.size.xy), vec2i(0), size - 1);
        let ray_distance = view_distance(from_depth + depth_change * t);
        let there = textureLoad(depth_texture, pixel, 0);
        let distance = view_distance(there);
        // Things are thought to be this thick, because their backs can't be seen.
        let thick = max(abs(ray_distance - before), 0.05 * ray_distance) + 0.1;
        before = ray_distance;
        if all(pixel == start_pixel) || there == 0.0 || distance > ray_distance
            || distance < ray_distance - thick {
            continue;
        }
        let surface = textureLoad(normal_texture, pixel, 0);
        if dot(decode_direction(surface.xy), direction) > 0.05 {
            // The ray came from behind, and that side is not in the picture.
            return Found(vec3f(0.0), false);
        }
        if surface.w > 0.0 {
            // What glows is only seen. The lamp inside it gives the light.
            continue;
        }
        let motion = textureLoad(motion_texture, pixel, 0).xy;
        return Found(lit_before(uv - motion), true);
    }
    // Nothing was in the way. If the sky is at the end, the ray has reached it.
    let last = clamp(vec2i((from_uv + across * end) * frame.size.xy), vec2i(0), size - 1);
    if uses(USE_SKY) && textureLoad(depth_texture, last, 0) == 0.0 {
        return Found(sky(direction), true);
    }
    return Found(vec3f(0.0), false);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy * 2u;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    if depth == 0.0 {
        textureStore(output, id.xy, vec4f(0.0));
        return;
    }
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw, depth);
    let normal = decode_direction(textureLoad(normal_texture, pixel, 0).xy);
    let start = position + normal * (0.005 + 0.002 * view_distance(depth));
    let around = basis(normal);
    seed_random(id.xy, frame.number);
    var sum = vec4f(0.0);
    for (var ray = 0u; ray < RAYS; ray++) {
        // More rays go where the surface gets more light from.
        let r = random();
        let angle = 2.0 * PI * random();
        let flat_direction = vec2f(cos(angle), sin(angle)) * sqrt(r);
        let direction = around * vec3f(flat_direction, sqrt(1.0 - r));
        let found = look(start, direction, random());
        if found.known {
            sum += vec4f(found.light, 1.0);
            continue;
        }
        // The best guess about a place that is not in the picture is that it looks like the rest.
        let anywhere = vec2f(random(), random());
        let surface = textureLoad(normal_texture, vec2u(anywhere * frame.size.xy), 0);
        if surface.w == 0.0 {
            sum += vec4f(lit_before(anywhere), 1.0) * GUESS;
        }
    }
    textureStore(output, id.xy, sum / f32(RAYS));
}
