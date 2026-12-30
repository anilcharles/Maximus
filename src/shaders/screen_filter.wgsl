// Makes the noisy light from screen_rays.wgsl smooth, with earlier frames and the pixels around.

@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var motion_texture: texture_2d<f32>;
@group(0) @binding(4) var input: texture_2d<f32>;
@group(0) @binding(5) var old_light: texture_2d<f32>;
// x: distance from the camera, y: how many frames the light is from
@group(0) @binding(6) var age_texture: texture_2d<f32>;
@group(0) @binding(7) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var new_age: texture_storage_2d<rgba16float, write>;

// The most frames that are mixed. More are smoother, but follow a moving light more slowly.
const FRAMES = 24.0;

fn half_size() -> vec2i {
    return (vec2i(frame.size.xy) + 1) / 2;
}

@compute @workgroup_size(8, 8)
fn remember(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy * 2u;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let found = textureLoad(input, id.xy, 0);
    let depth = textureLoad(depth_texture, pixel, 0);
    if depth == 0.0 {
        textureStore(output, id.xy, vec4f(0.0));
        textureStore(new_age, id.xy, vec4f(0.0));
        return;
    }
    let uv = (vec2f(pixel) + 0.5) * frame.size.zw;
    let position = world_position(uv, depth);
    let previous = frame.previous_view_projection * vec4f(position, 1.0);
    let distance = view_distance(depth);
    // Where this was, between the four closest places.
    let before = (uv - textureLoad(motion_texture, pixel, 0).xy) * frame.size.xy * 0.5 - 0.25;
    let base = vec2i(floor(before));
    let part = before - vec2f(base);
    var light = vec4f(0.0);
    var age = 0.0;
    var total = 0.0;
    for (var i = 0; i < 4; i++) {
        let corner = vec2i(i & 1, i >> 1u);
        let place = base + corner;
        if any(place < vec2i(0)) || any(place >= half_size()) {
            continue;
        }
        let known = textureLoad(age_texture, place, 0);
        // Something else was there, or nothing.
        if known.y == 0.0 || abs(known.x - previous.w) > 0.05 * distance + 0.02 {
            continue;
        }
        let shares = mix(1.0 - part, part, vec2f(corner));
        let weight = shares.x * shares.y;
        light += textureLoad(old_light, place, 0) * weight;
        age += known.y * weight;
        total += weight;
    }
    if total > 0.01 {
        light /= total;
        age = min(age / total, FRAMES - 1.0);
    } else {
        age = 0.0;
    }
    textureStore(output, id.xy, mix(light, found, 1.0 / (age + 1.0)));
    textureStore(new_age, id.xy, vec4f(distance, age + 1.0, 0.0, 0.0));
}

struct Point {
    position: vec3f,
    normal: vec3f,
    distance: f32,
}

fn point_at(pixel: vec2i, depth: f32) -> Point {
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw, depth);
    let normal = decode_direction(textureLoad(normal_texture, pixel, 0).xy);
    return Point(position, normal, view_distance(depth));
}

// How much a place says about another: a lot if both are on the same flat surface.
fn likeness(here: Point, pixel: vec2i) -> f32 {
    let depth = textureLoad(depth_texture, pixel, 0);
    if depth == 0.0 {
        return 0.0;
    }
    let there = point_at(pixel, depth);
    let off_plane = abs(dot(there.position - here.position, here.normal)) / here.distance;
    return pow(saturate(dot(here.normal, there.normal)), 16.0) * exp(-off_plane * 100.0);
}

@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) id: vec3u) {
    let pixel = vec2i(id.xy * 2u);
    if any(pixel >= vec2i(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    if depth == 0.0 {
        textureStore(output, id.xy, vec4f(0.0));
        return;
    }
    let here = point_at(pixel, depth);
    // Fresh light is noisier, and needs more pixels.
    let age = textureLoad(age_texture, id.xy, 0).y;
    let spread = mix(3.0, 2.0, saturate(age / FRAMES));
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let place = vec2i(id.xy) + vec2i(round(vec2f(f32(x), f32(y)) * spread));
            if any(place < vec2i(0)) || any(place * 2 >= vec2i(frame.size.xy)) {
                continue;
            }
            let weight = likeness(here, place * 2) * exp(-f32(x * x + y * y) * 0.2);
            sum += textureLoad(input, place, 0) * weight;
            total += weight;
        }
    }
    textureStore(output, id.xy, sum / max(total, 1e-6));
}

@compute @workgroup_size(8, 8)
fn enlarge(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(frame.size.xy)) {
        return;
    }
    let pixel = vec2i(id.xy);
    let depth = textureLoad(depth_texture, pixel, 0);
    if depth == 0.0 {
        return;
    }
    let here = point_at(pixel, depth);
    let base = pixel / 2;
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var y = -1; y <= 2; y++) {
        for (var x = -1; x <= 2; x++) {
            let place = base + vec2i(x, y);
            if any(place < vec2i(0)) || any(place * 2 >= vec2i(frame.size.xy)) {
                continue;
            }
            let away = vec2f(place * 2 - pixel);
            let weight = (likeness(here, place * 2) + 1e-4) * exp(-dot(away, away) * 0.15);
            sum += textureLoad(input, place, 0) * weight;
            total += weight;
        }
    }
    let found = sum / max(total, 1e-6);
    let light = found.rgb / max(found.a, 1e-3) * PI;
    // The rays already know what is in the way, so ambient occlusion would count it twice.
    textureStore(output, id.xy, vec4f(light, 0.0));
}
