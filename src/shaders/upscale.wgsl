// Makes a small picture large with what earlier frames showed, on any graphics card. Each frame is
// drawn a fraction of a pixel to the side of the one before, see upscaler.rs. In the spirit of
// "High Quality Temporal Supersampling" (Karis, 2014).

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var motion_texture: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
// The finished picture of the frame before. a: how much it knows, in frames
@group(0) @binding(5) var history: texture_2d<f32>;
@group(0) @binding(6) var output: texture_storage_2d<rgba16float, write>;
// x: 1 if there is no earlier frame
@group(0) @binding(7) var<uniform> start: vec4f;

// How many frames count at most, where nothing moves and where something does.
const LONGEST = 24.0;
const MOVING = 5.0;
// How quickly a pixel counts less the further away it is.
const NARROW = 4.0;
const NARROW_MOVING = 2.0;
// How far earlier colors may be from those nearby, in standard deviations.
const REACH = 3.0;
const REACH_MOVING = 1.0;
// How many times as close as the farthest neighbour something may be to belong to the same surface.
const SAME = 1.05;

// Very bright pixels would flicker if they counted as much as the others.
fn tame(light: vec3f) -> vec3f {
    return light / (1.0 + max(light.r, max(light.g, light.b)));
}

fn untame(light: vec3f) -> vec3f {
    return light / max(1.0 - max(light.r, max(light.g, light.b)), 1e-4);
}

// Brightness apart from color, which makes a tighter box around the colors nearby.
fn split(c: vec3f) -> vec3f {
    return vec3f(dot(c, vec3f(0.25, 0.5, 0.25)), 0.5 * (c.r - c.b), dot(c, vec3f(-0.25, 0.5, -0.25)));
}

fn join(c: vec3f) -> vec3f {
    let rest = c.x - c.z;
    return vec3f(rest + c.y, c.x + c.z, rest - c.y);
}

// Sharper than the graphics card's own way to read between pixels, or the picture would get a
// little blurrier with every frame that moves.
fn known_at(uv: vec2f) -> vec4f {
    let size = vec2f(textureDimensions(history));
    let place = uv * size;
    let middle = floor(place - 0.5) + 0.5;
    let f = place - middle;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let near = (middle - 1.0) / size;
    let far = (middle + 2.0) / size;
    let both = (middle + w2 / w12) / size;
    // The four corners count for almost nothing.
    var sum = textureSampleLevel(history, linear_sampler, both, 0.0) * w12.x * w12.y;
    sum += textureSampleLevel(history, linear_sampler, vec2f(near.x, both.y), 0.0) * w0.x * w12.y;
    sum += textureSampleLevel(history, linear_sampler, vec2f(far.x, both.y), 0.0) * w3.x * w12.y;
    sum += textureSampleLevel(history, linear_sampler, vec2f(both.x, near.y), 0.0) * w12.x * w0.y;
    sum += textureSampleLevel(history, linear_sampler, vec2f(both.x, far.y), 0.0) * w12.x * w3.y;
    let all = w12.x * w12.y + (w0.x + w3.x) * w12.y + w12.x * (w0.y + w3.y);
    return max(sum / all, vec4f(0.0));
}

@compute @workgroup_size(8, 8)
fn upscale(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(output);
    if any(id.xy >= size) {
        return;
    }
    let small = vec2f(textureDimensions(picture));
    let last = vec2i(small) - 1;
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    // Where this is in the small picture, which was drawn to the side.
    let place = uv * small + frame.jitter.xy * vec2f(0.5, -0.5) * small;
    let middle = vec2i(floor(place));

    // Edges move with what is in front.
    var nearest = -1.0;
    var farthest = 2.0;
    var nearest_at = middle;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = clamp(middle + vec2i(x, y), vec2i(0), last);
            let depth = textureLoad(depth_texture, at, 0);
            farthest = min(farthest, depth);
            if depth > nearest {
                nearest = depth;
                nearest_at = at;
            }
        }
    }
    var motion = textureLoad(motion_texture, nearest_at, 0).xy;
    if nearest <= 0.0 {
        // The sky only moves when the camera turns.
        let direction = world_position(uv, 1e-4) - frame.camera_position.xyz;
        let before = frame.previous_view_projection * vec4f(direction, 0.0);
        let here = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0) - frame.jitter.xy;
        motion = select(vec2f(0.0), (here - before.xy / before.w) * vec2f(0.5, -0.5), before.w > 0.0);
    } else if nearest < farthest * SAME {
        // On one surface, a neighbour moves a little differently. Taking that for this place would add
        // up over the frames, and blur everything that the camera goes past.
        motion = textureSampleLevel(motion_texture, linear_sampler, place / small, 0.0).xy;
    }
    let still = 1.0 - saturate(length(motion * vec2f(size)));

    var sum = vec3f(0.0);
    var weights = 0.0;
    var closest_weight = 0.0;
    var mean = vec3f(0.0);
    var squares = vec3f(0.0);
    // Narrower than a small pixel, so that each frame adds what it shows best.
    let narrow = mix(NARROW_MOVING, NARROW, still) * f32(size.y) / small.y;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = clamp(middle + vec2i(x, y), vec2i(0), last);
            let away = vec2f(middle + vec2i(x, y)) + 0.5 - place;
            let color = split(tame(textureLoad(picture, at, 0).rgb));
            let weight = exp(-narrow * dot(away, away));
            sum += color * weight;
            weights += weight;
            closest_weight = max(closest_weight, weight);
            mean += color;
            squares += color * color;
        }
    }
    let now = sum / max(weights, 1e-6);
    mean /= 9.0;
    let spread = sqrt(max(squares / 9.0 - mean * mean, vec3f(0.0)));

    let before = uv - motion;
    var color = now;
    var known = 0.0;
    if start.x == 0.0 && all(before > vec2f(0.0)) && all(before < vec2f(1.0)) {
        let found = known_at(before);
        // Something else may have been there. Where nothing moves, thin things are only in some of
        // the frames, and must not be lost in the others.
        let reach = spread * mix(REACH_MOVING, REACH, still) + 0.002;
        let old = clamp(split(tame(found.rgb)), mean - reach, mean + reach);
        known = min(found.a, mix(MOVING, LONGEST, still));
        color = mix(old, now, closest_weight / (known + closest_weight));
    }
    textureStore(output, id.xy, vec4f(untame(max(join(color), vec3f(0.0))), known + closest_weight));
}
