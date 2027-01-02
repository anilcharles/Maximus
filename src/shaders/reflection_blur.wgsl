// Puts what rays found together with what the picture shows. Rough surfaces mirror a blur of it, the wider the
// further away it is.

@group(0) @binding(1) var depth_texture: texture_depth_2d;
@group(0) @binding(2) var normal_texture: texture_2d<f32>;
@group(0) @binding(3) var in_picture: texture_2d<f32>;
@group(0) @binding(4) var from_rays: texture_2d<f32>;
@group(0) @binding(5) var output: texture_storage_2d<rgba16float, write>;

// Must match reflections.wgsl and reflection_rays.wgsl.
const ROUGH = vec2f(0.45, 0.65);
const ENOUGH = 0.98;
const SAMPLES = 24u;
// In pixels.
const WIDEST = 80.0;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let seen = textureLoad(in_picture, pixel, 0);
    let ray = textureLoad(from_rays, pixel, 0);
    if ray.a < 0.0 {
        textureStore(output, pixel, seen);
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    let surface = textureLoad(normal_texture, pixel, 0);
    let normal = decode_direction(surface.xy);
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw, depth);
    let away = view_distance(depth);
    // How wide the cone of a rough surface gets, as it is seen from the camera, if it hits nothing for long.
    let widest = min(ggx_alpha(surface.z) * 1.3 * frame.size.y / frame.slopes.y, WIDEST);
    var sum = vec4f(0.0);
    if widest > 0.7 {
        let turn = fract(52.9829189 * fract(dot(vec2f(pixel), vec2f(0.06711056, 0.00583715)))) * 2.0 * PI;
        // It is narrower where it hits something near. All around counts, or the outlines of what is mirrored
        // would stay sharp.
        var near = vec2f(ray.a / (ray.a + away), 1.0);
        for (var i = 0u; i < 8u; i++) {
            let at = around(pixel, i, 8u, widest, turn);
            let weight = alike(at, surface, position, normal, away);
            if weight > 0.0 {
                let far = textureLoad(from_rays, at, 0).a;
                near += vec2f(far / (far + away), 1.0) * weight * step(0.0, far);
            }
        }
        let radius = widest * near.x / near.y;
        for (var i = 0u; i < SAMPLES; i++) {
            let at = around(pixel, i, SAMPLES, radius, turn);
            var weight = alike(at, surface, position, normal, away);
            if weight <= 0.0 {
                continue;
            }
            let other_ray = textureLoad(from_rays, at, 0);
            var color = textureLoad(in_picture, at, 0);
            if other_ray.a >= 0.0 {
                color = vec4f(mix(other_ray.rgb, color.rgb, color.a), 1.0);
            }
            // The middle of the cone is the brightest.
            weight *= exp(-1.5 * (f32(i) + 0.5) / f32(SAMPLES)) * step(ENOUGH, color.a);
            // Single bright dots count less.
            sum += vec4f(color.rgb / (1.0 + brightest(color.rgb)), 1.0) * weight;
        }
    }
    if sum.a < 0.01 {
        sum = vec4f(ray.rgb / (1.0 + brightest(ray.rgb)), 1.0);
    }
    let mean = sum.rgb / sum.a;
    let found = mean / max(1.0 - brightest(mean), 1e-4);
    let fade = 1.0 - smoothstep(ROUGH.x, ROUGH.y, surface.z);
    textureStore(output, pixel, vec4f(mix(found, seen.rgb, seen.a), max(fade, seen.a)));
}

fn brightest(color: vec3f) -> f32 {
    return max(color.r, max(color.g, color.b));
}

// One of `count` places around a pixel
fn around(pixel: vec2u, index: u32, count: u32, radius: f32, turn: f32) -> vec2i {
    let angle = f32(index) * 2.39996323 + turn;
    let far = sqrt((f32(index) + 0.5) / f32(count)) * radius;
    return vec2i(round(vec2f(pixel) + vec2f(cos(angle), sin(angle)) * far));
}

// How much a pixel lies on the same surface, and is as rough.
fn alike(at: vec2i, surface: vec4f, position: vec3f, normal: vec3f, away: f32) -> f32 {
    if any(at < vec2i(0)) || any(at >= vec2i(frame.size.xy)) {
        return 0.0;
    }
    let other = textureLoad(normal_texture, at, 0);
    let depth = textureLoad(depth_texture, at, 0);
    // The sky is nowhere.
    if depth == 0.0 || other.w > 0.0 || other.z >= ROUGH.y {
        return 0.0;
    }
    let there = world_position((vec2f(at) + 0.5) * frame.size.zw, depth);
    let apart = abs(dot(there - position, normal)) / (0.01 * away);
    let turned = max(dot(decode_direction(other.xy), normal), 0.0);
    return exp(-apart) * pow(turned, 64.0) * exp(-abs(other.z - surface.z) * 20.0);
}
