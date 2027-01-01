// Turns a few paths of light into a smooth picture, while the scene or the camera moves.
//
// The light on every surface is kept from frame to frame, and follows the surface as it moves.
// What is still rough is blurred, but not across edges, and less the more is known. After
// "Spatiotemporal Variance-Guided Filtering" (Schied et al., 2017). Matte and glossy light are kept
// apart, both without the color of the surface, so that images on it stay sharp.
//
// Blurring takes the most time. In a picture that starts from one path for a block of pixels, it
// only looks at every other pixel of every other row, and `compose` makes the picture whole again along the edges of the
// surfaces.

@group(0) @binding(1) var<uniform> work: Work;
// x: the size of the gaps in `smooth_light` in pixels, before it is made larger for large blocks.
@group(0) @binding(2) var<uniform> gap: vec4u;
@group(0) @binding(3) var color_texture: texture_2d<f32>;
@group(0) @binding(4) var normal_texture: texture_2d<f32>;
@group(0) @binding(5) var depth_texture: texture_depth_2d;
@group(0) @binding(6) var motion_texture: texture_2d<f32>;
// From path_trace.wgsl, one for each block. a: how far away the surface is, or 0 for none.
@group(0) @binding(7) var new_matte: texture_2d<f32>;
@group(0) @binding(8) var new_glossy: texture_2d<f32>;
// rgb: light, a: the average of its squared brightness, or how uncertain it is when smoothing.
@group(0) @binding(9) var matte_texture: texture_2d<f32>;
@group(0) @binding(10) var glossy_texture: texture_2d<f32>;
// xy: normal, z: distance, w: from how many frames the light is.
@group(0) @binding(11) var surface_texture: texture_2d<f32>;
@group(0) @binding(12) var matte_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var glossy_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(14) var surface_output: texture_storage_2d<rgba16float, write>;
// The exact picture so far.
@group(0) @binding(15) var<storage, read> total: array<vec4f>;
// The history before any blur, for what must stay sharp.
@group(0) @binding(17) var sharp_matte: texture_2d<f32>;
@group(0) @binding(18) var sharp_glossy: texture_2d<f32>;

// Only for MetalFX, see metal_denoiser.rs.
@group(0) @binding(19) var roughness_output: texture_storage_2d<rgba16float, write>;

// The light that surfaces give off, or a single pixel if none does.
@group(0) @binding(16) var glow_texture: texture_2d<f32>;

// Must match `Work` in denoiser.rs.
struct Work {
    // The rows that have new samples.
    first_row: u32,
    end_row: u32,
    // There is one path for each block of this many pixels on a side.
    block: u32,
    // What the random numbers of the paths started from.
    seed: u32,
    // 1 if this picture shows another moment, or is seen from another place, than the last one.
    moved: u32,
    // The most frames that light is kept for.
    longest: f32,
    // How much of the exact picture to show, from 0 to 1.
    exact: f32,
    // How large the blocks were before the real samples, and how many of those are complete.
    preview_block: u32,
    samples: u32,
}

// Brighter light would not fit into 16 bits when it is squared.
const BRIGHTEST = 200.0;

// How large the blocks are that most of the light in a row is still from, from 1 to 4. Larger ones
// need more blur, but too much would also remove real light, such as the sun through a window.
fn blockiness(row: i32) -> f32 {
    var real = f32(work.samples);
    if work.block == 1u && u32(row) < work.end_row {
        real += 1.0;
    }
    return clamp(f32(work.preview_block) / (1.0 + 0.5 * real), 1.0, 4.0);
}

// How many pixels apart the blurred ones are. It stays the same for a picture that started from
// blocks, or the picture would jump once paths reach every pixel.
fn spacing() -> i32 {
    return select(1, 2, work.preview_block > 1u);
}

struct Pixel {
    normal: vec3f,
    roughness: f32,
    position: vec3f,
    distance: f32,
    // How far apart neighbouring pixels are on a surface that faces the camera.
    size: f32,
    // False for the sky and for what glows, which are never rough.
    is_lit: bool,
}

fn load_pixel(place: vec2i) -> Pixel {
    let depth = textureLoad(depth_texture, place, 0);
    let normal = textureLoad(normal_texture, place, 0);
    var pixel: Pixel;
    pixel.is_lit = depth > 0.0 && normal.w <= 0.0;
    pixel.normal = decode_direction(normal.xy);
    pixel.roughness = normal.z;
    pixel.distance = view_distance(depth);
    pixel.position = world_position((vec2f(place) + 0.5) * frame.size.zw, max(depth, 1e-9));
    pixel.size = 2.0 * frame.slopes.y * frame.size.w * pixel.distance;
    return pixel;
}

fn is_inside(place: vec2i) -> bool {
    return all(place >= vec2i(0)) && all(place < vec2i(frame.size.xy));
}

// The blurred light has one pixel for each square of `spacing` pixels on a side, at its top left.
fn is_inside_blurred(place: vec2i) -> bool {
    return all(place >= vec2i(0)) && all(place * spacing() < vec2i(frame.size.xy));
}

fn brightness(light: vec3f) -> f32 {
    return dot(light, vec3f(0.2126, 0.7152, 0.0722));
}

// From 1 for the same direction to 0. Glossy light depends more on it.
fn same_direction(a: vec3f, b: vec3f, sharpness: f32) -> f32 {
    return pow(saturate(dot(a, b)), sharpness);
}

// From 1 for the same flat surface to 0. `reach` is how many pixels are between the two.
fn same_plane(a: Pixel, position: vec3f, reach: f32) -> f32 {
    let height = abs(dot(position - a.position, a.normal));
    return exp(-height / (a.size * (1.0 + reach) * 0.7));
}

struct NewLight {
    matte: vec3f,
    glossy: vec3f,
    // How well it fits the pixel, from 0 to 1.
    trust: f32,
}

// The new samples around a pixel that are on the same surface.
fn new_light(place: vec2i, pixel: Pixel) -> NewLight {
    var out: NewLight;
    if work.block == 1u {
        let matte = textureLoad(new_matte, place, 0);
        out.matte = matte.rgb;
        out.glossy = textureLoad(new_glossy, place, 0).rgb;
        out.trust = select(0.0, 1.0, matte.a > 0.0);
        return out;
    }
    let block = f32(work.block);
    let center = place / i32(work.block);
    let blocks = (vec2i(frame.size.xy) + i32(work.block) - 1) / i32(work.block);
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = center + vec2i(x, y);
            if any(at < vec2i(0)) || any(at >= blocks) {
                continue;
            }
            let matte = textureLoad(new_matte, at, 0);
            if matte.a <= 0.0 {
                continue;
            }
            // Where path_trace.wgsl sent this path.
            let corner = vec2u(at) * work.block;
            seed_random(corner, work.seed);
            let sent = vec2f(corner) + random2() * block;
            let sample_place = min(vec2i(sent), vec2i(frame.size.xy) - 1);
            let other = load_pixel(sample_place);
            // Leaves and other small things may not be what the path really hit.
            if !other.is_lit || abs(other.distance - matte.a) > 0.05 * matte.a {
                continue;
            }
            let apart = sent - (vec2f(place) + 0.5);
            let near = exp(-dot(apart, apart) / (block * block * 0.5));
            let weight = near * same_direction(pixel.normal, other.normal, 32.0)
                * same_plane(pixel, other.position, length(apart));
            out.matte += matte.rgb * weight;
            out.glossy += textureLoad(new_glossy, at, 0).rgb * weight;
            sum += weight;
        }
    }
    if sum > 1e-4 {
        out.matte /= sum;
        out.glossy /= sum;
        out.trust = saturate(sum);
    }
    return out;
}

struct History {
    matte: vec4f,
    glossy: vec4f,
    count: f32,
}

// What earlier frames knew about the light at a pixel.
fn history(place: vec2i, pixel: Pixel) -> History {
    var out: History;
    if work.moved == 0u {
        out.matte = textureLoad(matte_texture, place, 0);
        out.glossy = textureLoad(glossy_texture, place, 0);
        out.count = textureLoad(surface_texture, place, 0).w;
        return out;
    }
    let motion = textureLoad(motion_texture, place, 0).xy;
    let before = vec2f(place) - motion * frame.size.xy;
    let corner = floor(before);
    let part = before - corner;
    let distance = (frame.previous_view_projection * vec4f(pixel.position, 1.0)).w;
    // The surface itself may have come closer. The distance also changes quickly along a surface that is seen from the side.
    let facing = max(dot(pixel.normal, normalize(frame.camera_position.xyz - pixel.position)), 0.03);
    let allowed = 0.03 * pixel.distance + 2.0 * pixel.size / facing;
    var sum = 0.0;
    for (var i = 0; i < 4; i++) {
        let offset = vec2i(i & 1, i >> 1u);
        let at = vec2i(corner) + offset;
        if !is_inside(at) {
            continue;
        }
        let known = textureLoad(surface_texture, at, 0);
        if known.w <= 0.0 || abs(known.z - distance) > allowed
            || dot(decode_direction(known.xy), pixel.normal) < 0.8 {
            continue;
        }
        let share = select(1.0 - part, part, offset == vec2i(1));
        let weight = share.x * share.y;
        out.matte += textureLoad(matte_texture, at, 0) * weight;
        out.glossy += textureLoad(glossy_texture, at, 0) * weight;
        out.count += known.w * weight;
        sum += weight;
    }
    if sum < 0.01 {
        return History();
    }
    out.matte /= sum;
    out.glossy /= sum;
    out.count /= sum;
    return out;
}

// Keeps a rare path that is far too bright from leaving a spot.
fn without_spikes(light: vec3f, known: vec4f, count: f32) -> vec3f {
    var most = BRIGHTEST;
    if count >= 4.0 {
        let average = brightness(known.rgb);
        let spread = sqrt(max(known.a - average * average, 0.0));
        most = min(most, average * 2.0 + spread * 4.0 + 0.05);
    }
    return light * min(1.0, most / max(brightness(light), 1e-6));
}

fn add(known: vec4f, light: vec3f, share: f32) -> vec4f {
    let bright = brightness(light);
    return mix(known, vec4f(light, bright * bright), share);
}

// Adds the new samples to what is known from earlier frames.
@compute @workgroup_size(8, 8)
fn accumulate(@builtin(global_invocation_id) id: vec3u) {
    let place = vec2i(id.xy);
    if !is_inside(place) {
        return;
    }
    let pixel = load_pixel(place);
    if !pixel.is_lit {
        textureStore(surface_output, place, vec4f(0.0));
        return;
    }
    var known = history(place, pixel);
    if id.y >= work.first_row && id.y < work.end_row {
        let light = new_light(place, pixel);
        if light.trust > 0.0 {
            known.count = min(known.count, work.longest - light.trust);
            let matte = without_spikes(light.matte, known.matte, known.count);
            let glossy = without_spikes(light.glossy, known.glossy, known.count);
            known.count += light.trust;
            known.matte = add(known.matte, matte, light.trust / known.count);
            // What a mirror shows doesn't move along with the mirror.
            var count = known.count;
            if work.moved != 0u {
                count = min(count, 2.0 + 60.0 * pixel.roughness);
            }
            known.glossy = add(known.glossy, glossy, min(light.trust / count, 1.0));
        }
    }
    textureStore(matte_output, place, known.matte);
    textureStore(glossy_output, place, known.glossy);
    let normal = encode_direction(pixel.normal);
    textureStore(surface_output, place, vec4f(normal, pixel.distance, known.count));
}

fn direction_sharpness(roughness: f32) -> f32 {
    return mix(400.0, 32.0, saturate(roughness * 2.0));
}

// Finds out how uncertain the light is: from how much it changed, or from the pixels around it
// if there were only a few frames. Also makes it smaller, if fewer pixels are blurred.
@compute @workgroup_size(8, 8)
fn estimate(@builtin(global_invocation_id) id: vec3u) {
    let blurred = vec2i(id.xy);
    if !is_inside_blurred(blurred) {
        return;
    }
    let place = blurred * spacing();
    let pixel = load_pixel(place);
    if !pixel.is_lit {
        return;
    }
    var matte = textureLoad(matte_texture, place, 0);
    var glossy = textureLoad(glossy_texture, place, 0);
    let count = textureLoad(surface_texture, place, 0).w;
    var frames = count;
    if count >= 4.0 && spacing() > 1 {
        // The matte light of the other three pixels of the square, as far as they are on the
        // same surface. Glossy light would get less sharp.
        var sum = 1.0;
        for (var i = 1; i < 4; i++) {
            let at = place + vec2i(i & 1, i >> 1u);
            if !is_inside(at) || textureLoad(surface_texture, at, 0).w < 4.0 {
                continue;
            }
            let other = load_pixel(at);
            let weight = same_plane(pixel, other.position, 1.0)
                * same_direction(pixel.normal, other.normal, 32.0);
            matte += textureLoad(matte_texture, at, 0) * weight;
            sum += weight;
        }
        matte /= sum;
    } else if count < 4.0 {
        matte = vec4f(0.0);
        glossy = vec4f(0.0);
        var sums = vec2f(1e-9);
        for (var y = -3; y <= 3; y++) {
            for (var x = -3; x <= 3; x++) {
                // Far enough apart to reach other blocks.
                let offset = vec2i(x, y) * i32(max(work.preview_block / 2u, 1u));
                let at = place + offset;
                if !is_inside(at) {
                    continue;
                }
                let other_count = textureLoad(surface_texture, at, 0).w;
                if other_count <= 0.0 {
                    continue;
                }
                let other = load_pixel(at);
                let plane = same_plane(pixel, other.position, length(vec2f(offset)));
                // Light from another surface is still better than none.
                let weights = other_count * (1e-5 + plane * vec2f(
                    same_direction(pixel.normal, other.normal, 32.0),
                    same_direction(pixel.normal, other.normal, direction_sharpness(pixel.roughness)),
                ));
                matte += textureLoad(matte_texture, at, 0) * weights.x;
                glossy += textureLoad(glossy_texture, at, 0) * weights.y;
                sums += weights;
            }
        }
        matte /= sums.x;
        glossy /= sums.y;
        // Hardly anything is known, so blur it well.
        frames = 1.0;
    }
    let bright = vec2f(brightness(matte.rgb), brightness(glossy.rgb));
    let spread = max(vec2f(matte.a, glossy.a) - bright * bright, vec2f(0.0)) / max(frames, 1.0);
    textureStore(matte_output, blurred, vec4f(matte.rgb, spread.x));
    textureStore(glossy_output, blurred, vec4f(glossy.rgb, spread.y));
}

// Blurs with the pixels around, with gaps between them that get larger in every pass.
@compute @workgroup_size(8, 8)
fn smooth_light(@builtin(global_invocation_id) id: vec3u) {
    let place = vec2i(id.xy);
    if !is_inside_blurred(place) {
        return;
    }
    let pixel = load_pixel(place * spacing());
    if !pixel.is_lit {
        return;
    }
    let matte = textureLoad(matte_texture, place, 0);
    let glossy = textureLoad(glossy_texture, place, 0);
    let bright = vec2f(brightness(matte.rgb), brightness(glossy.rgb));
    // Differences larger than this are more likely to be real than noise.
    // Neighbouring pixels share the few paths of large blocks, so they seem more certain.
    let block = blockiness(place.y * spacing());
    let noise = 4.0 * sqrt(block) * sqrt(vec2f(matte.a, glossy.a)) + 1e-4 + 0.005 * bright;
    // Up to 4 times as large, but the first stay small, or pixels in between would be left out.
    let wider = 1.0 + 0.25 * log2(block);
    // Counted in blurred pixels.
    let gap_size = max(i32(round(pow(f32(gap.x), wider))) / spacing(), 1);
    let reach = f32(gap_size * spacing());
    // A mirror shows its surroundings sharply.
    let glossy_reach = saturate(pixel.roughness * pixel.roughness * 80.0 / reach);
    let sharpness = direction_sharpness(pixel.roughness);
    var matte_sum = matte;
    var glossy_sum = glossy;
    var sums = vec2f(1.0);
    var squares = vec2f(1.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let offset = vec2i(x, y) * gap_size;
            let at = place + offset;
            if (x == 0 && y == 0) || !is_inside_blurred(at) {
                continue;
            }
            let other = load_pixel(at * spacing());
            if !other.is_lit {
                continue;
            }
            let other_matte = textureLoad(matte_texture, at, 0);
            let other_glossy = textureLoad(glossy_texture, at, 0);
            let kernel = select(0.5, 0.25, x != 0 && y != 0);
            let plane = kernel * same_plane(pixel, other.position, reach);
            let other_bright = vec2f(brightness(other_matte.rgb), brightness(other_glossy.rgb));
            let alike = exp(-abs(other_bright - bright) / noise);
            let rough = saturate(1.0 - 8.0 * abs(pixel.roughness - other.roughness));
            let weights = plane * alike * vec2f(
                same_direction(pixel.normal, other.normal, 32.0),
                same_direction(pixel.normal, other.normal, sharpness) * rough * glossy_reach,
            );
            matte_sum += vec4f(other_matte.rgb * weights.x, other_matte.a * weights.x * weights.x);
            glossy_sum += vec4f(other_glossy.rgb * weights.y, other_glossy.a * weights.y * weights.y);
            sums += weights;
        }
    }
    let matte_part = 1.0 / sums.x;
    let glossy_part = 1.0 / sums.y;
    textureStore(matte_output, place, matte_sum * vec4f(vec3f(matte_part), matte_part * matte_part));
    textureStore(
        glossy_output, place, glossy_sum * vec4f(vec3f(glossy_part), glossy_part * glossy_part));
}

// What a pixel shows, for the colors of its light.
fn load_surface(place: vec2i, view: vec3f) -> Surface {
    let color = textureLoad(color_texture, place, 0);
    let normal = textureLoad(normal_texture, place, 0);
    var surface: Surface;
    surface.normal = decode_direction(normal.xy);
    surface.view = view;
    surface.color = color.rgb;
    surface.roughness = normal.z;
    surface.metallic = color.a;
    surface.dull = unpack_leaf(normal.w).y;
    return surface;
}

fn direction_to_camera(place: vec2i, depth: f32) -> vec3f {
    let uv = (vec2f(place) + 0.5) * frame.size.zw;
    return normalize(frame.camera_position.xyz - world_position(uv, max(depth, 1e-4)));
}

// The new samples on their surfaces with all their noise, for MetalFX.
@compute @workgroup_size(8, 8)
fn noisy_picture(@builtin(global_invocation_id) id: vec3u) {
    let place = vec2i(id.xy);
    if !is_inside(place) {
        return;
    }
    let depth = textureLoad(depth_texture, place, 0);
    let view = direction_to_camera(place, depth);
    var light = background(-view);
    if depth > 0.0 {
        let normal = textureLoad(normal_texture, place, 0);
        light = textureLoad(color_texture, place, 0).rgb * normal.w;
        if normal.w <= 0.0 {
            let surface = load_surface(place, view);
            let found = new_light(place, load_pixel(place));
            light = found.matte * matte_color(surface) + found.glossy * glossy_color(surface);
            if all(vec2u(place) < textureDimensions(glow_texture)) {
                light += textureLoad(glow_texture, place, 0).rgb;
            }
        }
        let far = world_position((vec2f(place) + 0.5) * frame.size.zw, depth);
        light = fog(light, -view, distance(frame.camera_position.xyz, far));
    }
    textureStore(matte_output, place, vec4f(min(light, vec3f(BRIGHTEST)), 1.0));
}

// What the surfaces look like, also for MetalFX.
@compute @workgroup_size(8, 8)
fn plain_surfaces(@builtin(global_invocation_id) id: vec3u) {
    let place = vec2i(id.xy);
    if !is_inside(place) {
        return;
    }
    let depth = textureLoad(depth_texture, place, 0);
    var matte = vec3f(0.0);
    var glossy = vec3f(0.0);
    var normal = vec3f(0.0);
    var roughness = 1.0;
    if depth > 0.0 {
        let surface = load_surface(place, direction_to_camera(place, depth));
        matte = matte_color(surface);
        glossy = glossy_color(surface);
        normal = surface.normal;
        roughness = surface.roughness;
    }
    textureStore(matte_output, place, vec4f(matte, 1.0));
    textureStore(glossy_output, place, vec4f(glossy, 1.0));
    textureStore(surface_output, place, vec4f(normal, 0.0));
    textureStore(roughness_output, place, vec4f(roughness));
}

// Mixes what MetalFX made with the exact picture.
@compute @workgroup_size(8, 8)
fn mix_with_exact(@builtin(global_invocation_id) id: vec3u) {
    let place = vec2i(id.xy);
    if !is_inside(place) {
        return;
    }
    var light = textureLoad(matte_texture, place, 0).rgb;
    if work.exact > 0.0 {
        let sum = total[id.y * u32(frame.size.x) + id.x];
        light = mix(light, sum.rgb / max(sum.w, 1.0), work.exact);
    }
    textureStore(matte_output, place, vec4f(light, 1.0));
}

struct Found {
    matte: vec3f,
    glossy: vec3f,
}

// The light at a pixel, from the up to four blurred pixels around it that are on the same surface.
fn whole_size(place: vec2i, pixel: Pixel) -> Found {
    let part = vec2f(place & vec2i(1)) * 0.5;
    var out: Found;
    var sums = vec2f(0.0);
    for (var i = 0; i < 4; i++) {
        let offset = vec2i(i & 1, i >> 1u);
        let at = place / 2 + offset;
        if !is_inside_blurred(at) {
            continue;
        }
        let other = load_pixel(at * 2);
        if !other.is_lit {
            continue;
        }
        let share = select(1.0 - part, part, offset == vec2i(1));
        // A little of the others too, for a pixel whose own side of an edge has no other.
        let plane = (share.x * share.y + 0.001) * same_plane(pixel, other.position, 2.0);
        let rough = saturate(1.0 - 8.0 * abs(pixel.roughness - other.roughness));
        // Light from another surface is still better than none.
        let weights = 1e-9 + plane * vec2f(
            same_direction(pixel.normal, other.normal, 32.0),
            same_direction(pixel.normal, other.normal, direction_sharpness(pixel.roughness)) * rough,
        );
        out.matte += textureLoad(matte_texture, at, 0).rgb * weights.x;
        out.glossy += textureLoad(glossy_texture, at, 0).rgb * weights.y;
        sums += weights;
    }
    out.matte /= max(sums.x, 1e-9);
    out.glossy /= max(sums.y, 1e-9);
    // Thin things, such as leaves, may have nothing of their own around them. Their history is
    // better then, if it is from enough frames.
    if textureLoad(surface_texture, place, 0).w >= 4.0 {
        let sharp = textureLoad(sharp_glossy, place, 0).rgb;
        // A mirror shows its surroundings sharply.
        let blurry = saturate(pixel.roughness * pixel.roughness * 40.0);
        out.glossy = mix(sharp, out.glossy, select(0.0, blurry, sums.y > 1e-5));
        if sums.x <= 1e-5 {
            out.matte = textureLoad(sharp_matte, place, 0).rgb;
        }
    } else if sums.x < 1e-5 {
        // Nothing is known here at all, so take what the pixels around know.
        var count = 0.0;
        for (var y = -3; y <= 3; y++) {
            for (var x = -3; x <= 3; x++) {
                let at = place + vec2i(x, y);
                if is_inside(at) && textureLoad(surface_texture, at, 0).w > 0.0 {
                    out.matte += textureLoad(sharp_matte, at, 0).rgb;
                    out.glossy += textureLoad(sharp_glossy, at, 0).rgb;
                    count += 1.0;
                }
            }
        }
        out.matte /= max(count, 1.0);
        out.glossy /= max(count, 1.0);
    }
    return out;
}

// Puts the light back on the surfaces.
@compute @workgroup_size(8, 8)
fn compose(@builtin(global_invocation_id) id: vec3u) {
    let place = vec2i(id.xy);
    if !is_inside(place) {
        return;
    }
    let depth = textureLoad(depth_texture, place, 0);
    let uv = (vec2f(place) + 0.5) * frame.size.zw;
    let to_camera = frame.camera_position.xyz - world_position(uv, max(depth, 1e-4));
    let view = normalize(to_camera);
    var light = background(-view);
    if depth > 0.0 {
        let color = textureLoad(color_texture, place, 0);
        let normal = textureLoad(normal_texture, place, 0);
        light = color.rgb * normal.w;
        if normal.w <= 0.0 {
            let surface = load_surface(place, view);
            var found: Found;
            if spacing() > 1 {
                found = whole_size(place, load_pixel(place));
            } else {
                found.matte = textureLoad(matte_texture, place, 0).rgb;
                found.glossy = textureLoad(glossy_texture, place, 0).rgb;
            }
            light = found.matte * matte_color(surface) + found.glossy * glossy_color(surface);
            if all(vec2u(place) < textureDimensions(glow_texture)) {
                light += textureLoad(glow_texture, place, 0).rgb;
            }
        }
        light = fog(light, -view, distance(frame.camera_position.xyz, world_position(uv, depth)));
    }
    if work.exact > 0.0 {
        let sum = total[id.y * u32(frame.size.x) + id.x];
        light = mix(light, sum.rgb / max(sum.w, 1.0), work.exact);
    }
    textureStore(matte_output, place, vec4f(light, 1.0));
}
