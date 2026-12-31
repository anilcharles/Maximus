// Light that goes into skin or wax comes out a little further, red light the furthest. Adds the
// difference that this makes to the lit picture. With the profile of "Approximate Reflectance Profiles
// for Efficient Subsurface Scattering" (Christensen and Burley, 2015), and the sampling of "Sampling
// Burley's Normalized Diffusion Profiles" (Golubev, 2019).

@group(0) @binding(1) var color_texture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
// The matte light on each such surface without its color, and how far light gets in it, in meters.
@group(0) @binding(3) var matte_texture: texture_2d<f32>;

const PLACES = 32u;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0);
    return vec4f(corner, 0.0, 1.0);
}

// How much of the light comes out at a distance, for each square meter.
fn profile(shape: vec3f, distance: f32) -> vec3f {
    let part = exp(-distance / (3.0 * shape));
    return (part * part * part + part) / (8.0 * PI * shape * max(distance, 1e-6));
}

// How far away this part of all the light has come out.
fn distance_of(shape: f32, part: f32) -> f32 {
    let u = 1.0 - part;
    let g = 1.0 + 4.0 * u * (2.0 * u + sqrt(1.0 + 4.0 * u * u));
    let root = pow(g, 1.0 / 3.0);
    return 3.0 * shape * log((1.0 + 1.0 / root + root) / (4.0 * u));
}

@fragment
fn fs_main(@builtin(position) clip: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(clip.xy);
    let here = textureLoad(matte_texture, pixel, 0);
    if here.a <= 0.0 {
        discard;
    }
    let color = textureLoad(color_texture, pixel, 0).rgb;
    let depth = view_distance(textureLoad(depth_texture, pixel, 0));
    // Colors that a thing takes more of get less far in it.
    let bright = color / max(max(color.r, max(color.g, color.b)), 1e-3);
    let shape = here.a / 3.0 * max(bright * bright, vec3f(0.1));
    let furthest = max(shape.r, max(shape.g, shape.b));
    let pixel_size = 2.0 * frame.slopes.y * frame.size.w * depth;
    // Too far away to be seen.
    if distance_of(furthest, 0.8) < 0.5 * pixel_size {
        discard;
    }
    var turn = fract(52.9829189 * fract(dot(vec2f(pixel), vec2f(0.06711056, 0.00583715))));
    if uses(USE_UPSCALING) {
        turn = fract(turn + f32(frame.number % 16u) * 0.618);
    }
    let size = vec2i(frame.size.xy);
    var sum = vec3f(0.0);
    var weights = vec3f(0.0);
    for (var i = 0u; i < PLACES; i++) {
        let far = distance_of(furthest, (f32(i) + 0.5) / f32(PLACES));
        let angle = (f32(i) * 0.381966 + turn) * 2.0 * PI;
        let place = pixel + vec2i(round(vec2f(cos(angle), sin(angle)) * far / pixel_size));
        if any(place < vec2i(0)) || any(place >= size) {
            continue;
        }
        let there = textureLoad(matte_texture, place, 0);
        if there.a <= 0.0 {
            continue;
        }
        let deeper = view_distance(textureLoad(depth_texture, place, 0)) - depth;
        let chance = profile(vec3f(furthest), far).r;
        let weight = profile(shape, sqrt(far * far + deeper * deeper)) / chance;
        sum += there.rgb * weight;
        weights += weight;
    }
    let blurred = sum / max(weights, vec3f(1e-5));
    var change = select(here.rgb, blurred, weights > vec3f(1e-4)) - here.rgb;
    if !uses(USE_VOLUMETRICS) {
        // Otherwise there is no fog in the picture yet.
        let place = world_position(
            clip.xy * frame.size.zw, textureLoad(depth_texture, pixel, 0));
        // What `fog` leaves of a color.
        let far = distance(place, frame.camera_position.xyz);
        change *= exp(-pow(far * frame.horizon.w, 2.0));
    }
    return vec4f(change * color, 0.0);
}
