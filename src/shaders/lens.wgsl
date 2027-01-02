// What a camera's lens and shutter do to the finished picture: things out of focus are blurred, and
// so is what moves. Sizes are in pixels of the finished picture, which can be larger than the one
// that depths and motions were drawn for.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var motion_texture: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
// For each tile: xy: the fastest motion, z: the largest blur
@group(0) @binding(5) var tiles: texture_2d<f32>;
@group(0) @binding(6) var tiles_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var<storage, read_write> focus: Focus;
// How much of the way to another distance it focuses now.
@group(0) @binding(9) var<uniform> steps: vec4f;

struct Focus {
    // 1 / the distance that is sharp
    near: f32,
    // 0 before the first picture.
    is_known: u32,
}

// Must match `TILE` in lens.rs. Nothing is blurred further than this.
const TILE = 32u;
const FURTHEST = 31.0;
const FOCUS_SAMPLES = 48u;
const MOTION_SAMPLES = 16u;
// The part of the time from one picture to the next that the shutter is open, as in films.
const SHUTTER = 0.5;

fn distance_at(uv: vec2f) -> f32 {
    let size = vec2f(textureDimensions(depth_texture));
    let pixel = vec2u(clamp(uv * size, vec2f(0.0), size - 1.0));
    return min(view_distance(textureLoad(depth_texture, pixel, 0)), 1e5);
}

// The radius of the disc that a point becomes.
fn focus_blur(distance: f32) -> f32 {
    let height = f32(textureDimensions(picture).y);
    return min(frame.lens.x * abs(focus.near - 1.0 / distance) * height, min(FURTHEST, height * 0.025));
}

// How far it moves to each side while the shutter is open.
fn motion_blur(uv: vec2f) -> vec2f {
    let size = vec2f(textureDimensions(depth_texture));
    let pixel = vec2u(clamp(uv * size, vec2f(0.0), size - 1.0));
    var motion = textureLoad(motion_texture, pixel, 0).xy;
    if textureLoad(depth_texture, pixel, 0) == 0.0 {
        // The sky only moves when the camera turns.
        let direction = world_position(uv, 1e-4) - frame.camera_position.xyz;
        let before = frame.previous_view_projection * vec4f(direction, 0.0);
        let now = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0) - frame.jitter.xy;
        motion = select(vec2f(0.0), (now - before.xy / before.w) * vec2f(0.5, -0.5), before.w > 0.0);
    }
    let blur = motion * vec2f(textureDimensions(picture)) * SHUTTER * 0.5 / max(frame.wind.w, 1.0);
    return blur * min(1.0, FURTHEST / max(length(blur), 1e-4));
}

fn noise(pixel: vec2u) -> f32 {
    return fract(52.9829189 * fract(dot(vec2f(pixel), vec2f(0.06711056, 0.00583715))));
}

// Focuses on what is in the middle of the picture, unless the camera says how far away.
@compute @workgroup_size(1)
fn find_focus() {
    if frame.lens.y > 0.0 {
        focus.near = 1.0 / frame.lens.y;
        focus.is_known = 1u;
        return;
    }
    var near = 0.0;
    for (var i = 0u; i < 25u; i++) {
        let offset = vec2f(f32(i % 5u), f32(i / 5u)) - 2.0;
        near += 1.0 / distance_at(0.5 + offset * 0.01) / 25.0;
    }
    focus.near = mix(focus.near, near, select(steps.x, 1.0, focus.is_known == 0u));
    focus.is_known = 1u;
}

@compute @workgroup_size(8, 8)
fn find_tiles(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(tiles_out)) {
        return;
    }
    let size = vec2f(textureDimensions(picture));
    var fastest = vec2f(0.0);
    var largest = 0.0;
    for (var y = 1u; y < TILE; y += 2u) {
        for (var x = 1u; x < TILE; x += 2u) {
            let uv = min(vec2f(id.xy * TILE + vec2u(x, y)) / size, vec2f(1.0));
            if uses(USE_DEPTHOFFIELD) {
                largest = max(largest, focus_blur(distance_at(uv)));
            }
            if uses(USE_MOTIONBLUR) {
                let blur = motion_blur(uv);
                if dot(blur, blur) > dot(fastest, fastest) {
                    fastest = blur;
                }
            }
        }
    }
    textureStore(tiles_out, id.xy, vec4f(fastest, largest, 0.0));
}

// Blur reaches into the next tile.
@compute @workgroup_size(8, 8)
fn spread_tiles(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2i(textureDimensions(tiles_out));
    if any(vec2i(id.xy) >= size) {
        return;
    }
    var most = vec3f(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = clamp(vec2i(id.xy) + vec2i(x, y), vec2i(0), size - 1);
            let tile = textureLoad(tiles, at, 0).xyz;
            most.z = max(most.z, tile.z);
            if dot(tile.xy, tile.xy) > dot(most.xy, most.xy) {
                most = vec3f(tile.xy, most.z);
            }
        }
    }
    textureStore(tiles_out, id.xy, vec4f(most, 0.0));
}

@compute @workgroup_size(8, 8)
fn blur_by_focus(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2f(textureDimensions(output));
    if any(vec2f(id.xy) >= size) {
        return;
    }
    let own = textureLoad(picture, id.xy, 0).rgb;
    let reach = textureLoad(tiles, id.xy / TILE, 0).z;
    if reach < 0.5 {
        textureStore(output, id.xy, vec4f(own, 0.0));
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / size;
    let distance = distance_at(uv);
    let blur = focus_blur(distance);
    // As many pixels as each sample stands for.
    let share = reach * reach / f32(FOCUS_SAMPLES);
    let turn = noise(id.xy) * 2.0 * PI;
    // What is closer covers what is behind it, and the rest is mixed.
    var close = vec4f(0.0);
    var rest = vec4f(own, 1.0) / max(blur * blur, 1.0);
    for (var i = 0u; i < FOCUS_SAMPLES; i++) {
        let radius = sqrt((f32(i) + 0.5) / f32(FOCUS_SAMPLES)) * reach;
        let angle = f32(i) * 2.399963 + turn;
        let there = uv + vec2f(cos(angle), sin(angle)) * radius / size;
        if any(there <= vec2f(0.0)) || any(there >= vec2f(1.0)) {
            continue;
        }
        let far = distance_at(there);
        let closer = saturate((distance - far) / (0.05 * distance) - 0.5);
        var spread = focus_blur(far);
        // What is sharp hides what is behind it, however blurred that is.
        spread = mix(min(spread, max(blur, 0.5)), spread, closer);
        let weight = saturate(spread - radius + 0.5) * share / max(spread * spread, 1.0);
        let light = vec4f(textureSampleLevel(picture, linear_sampler, there, 0.0).rgb, 1.0) * weight;
        close += light * closer;
        rest += light * (1.0 - closer);
    }
    let covered = saturate(close.a);
    let mixed = mix(rest.rgb / rest.a, close.rgb / max(close.a, 1e-6), covered);
    // The next step only smooths what is blurred.
    textureStore(output, id.xy, vec4f(mixed, max(covered, saturate(blur - 0.5))));
}

// Removes the grain that few samples leave.
@compute @workgroup_size(8, 8)
fn smooth_focus(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2i(textureDimensions(output));
    let pixel = vec2i(id.xy);
    if any(pixel >= size) {
        return;
    }
    let own = textureLoad(picture, pixel, 0);
    var sum = vec4f(own.rgb, 1.0);
    if own.a > 0.0 {
        for (var i = 0; i < 9; i++) {
            let at = clamp(pixel + vec2i(i % 3, i / 3) - 1, vec2i(0), size - 1);
            let light = textureLoad(picture, at, 0);
            sum += vec4f(light.rgb, 1.0) * (light.a * own.a);
        }
    }
    textureStore(output, pixel, vec4f(sum.rgb / sum.a, 1.0));
}

// From "A Reconstruction Filter for Plausible Motion Blur" (McGuire et al., 2012).
@compute @workgroup_size(8, 8)
fn blur_by_motion(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2f(textureDimensions(output));
    if any(vec2f(id.xy) >= size) {
        return;
    }
    let own = textureLoad(picture, id.xy, 0).rgb;
    let shift = noise(id.xy) - 0.5;
    // Look up the tile a little beside, or their borders would be seen.
    let beside = vec2i(vec2f(shift, noise(id.yx) - 0.5) * f32(TILE) * 0.5);
    let tile = clamp((vec2i(id.xy) + beside) / i32(TILE), vec2i(0),
        vec2i(textureDimensions(tiles)) - 1);
    let fastest = textureLoad(tiles, tile, 0).xy;
    if dot(fastest, fastest) < 0.25 {
        textureStore(output, id.xy, vec4f(own, 1.0));
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / size;
    let distance = distance_at(uv);
    let blur = max(length(motion_blur(uv)), 0.5);
    var total = 1.0 / blur;
    var sum = own * total;
    for (var i = 0u; i < MOTION_SAMPLES; i++) {
        let part = mix(-1.0, 1.0, (f32(i) + shift + 1.0) / f32(MOTION_SAMPLES + 1u));
        let there = uv + fastest * part / size;
        if any(there <= vec2f(0.0)) || any(there >= vec2f(1.0)) {
            continue;
        }
        let away = length(fastest) * abs(part);
        let far = distance_at(there);
        let other = max(length(motion_blur(there)), 0.5);
        let soft = 0.05 * min(distance, far);
        let is_close = saturate(1.0 - (far - distance) / soft);
        let is_behind = saturate(1.0 - (distance - far) / soft);
        let weight = is_close * saturate(1.0 - away / other)
            + is_behind * saturate(1.0 - away / blur)
            + 2.0 * (1.0 - smoothstep(0.95 * other, 1.05 * other, away))
                * (1.0 - smoothstep(0.95 * blur, 1.05 * blur, away));
        total += weight;
        sum += weight * textureSampleLevel(picture, linear_sampler, there, 0.0).rgb;
    }
    textureStore(output, id.xy, vec4f(sum / total, 1.0));
}
