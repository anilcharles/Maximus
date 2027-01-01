// Turns single rays into smooth shadows: keeps what earlier frames found, and blurs what is still
// uncertain, but not across edges. After "Spatiotemporal Variance-Guided Filtering" (Schied et al.,
// 2017), for one value that has no color of the surface in it.

@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var motion_texture: texture_2d<f32>;
@group(0) @binding(4) var new_part: texture_2d<f32>;
// rgb: the part of the lamps' light that arrives, or the light itself if many lamps overlap, a: the average of its squared brightness, or how
// uncertain it is while blurring.
@group(0) @binding(5) var known_part: texture_2d<f32>;
// xy: normal, z: distance, w: how many frames are known
@group(0) @binding(6) var known_surface: texture_2d<f32>;
@group(0) @binding(7) var part_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var surface_output: texture_storage_2d<rgba16float, write>;
// x: how many pixels apart the blurred ones are, y: 1 if this is the last blur
@group(0) @binding(9) var<uniform> gap: vec4u;
// See lamp_rays.wgsl.
@group(0) @binding(10) var whole: texture_2d<f32>;

fn brightness(light: vec3f) -> f32 {
    return dot(light, vec3f(0.2126, 0.7152, 0.0722));
}

fn is_inside(place: vec2i) -> bool {
    return all(place >= vec2i(0)) && all(place < vec2i(frame.size.xy));
}

@compute @workgroup_size(8, 8)
fn accumulate(@builtin(global_invocation_id) id: vec3u) {
    let pixel = vec2i(id.xy);
    if !is_inside(pixel) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    let normal = textureLoad(normal_texture, pixel, 0).xy;
    let distance = view_distance(depth);
    let found = textureLoad(new_part, pixel, 0);
    if found.a <= 0.0 {
        textureStore(part_output, pixel, vec4f(1.0 - frame.lens.w));
        textureStore(surface_output, pixel, vec4f(normal, distance, 0.0));
        return;
    }
    // Where this was in the previous frame, between four pixels.
    let motion = textureLoad(motion_texture, pixel, 0).xy;
    let uv = (vec2f(pixel) + 0.5) * frame.size.zw - motion
        + (frame.previous_jitter.xy - frame.jitter.xy) * vec2f(0.5, -0.5);
    let place = uv * frame.size.xy - 0.5;
    let first = vec2i(floor(place));
    let part = place - vec2f(first);
    let direction = decode_direction(normal);
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw, max(depth, 1e-9));
    let before = frame.previous_view_projection
        * vec4f(position, 1.0);
    var sum = vec4f(0.0);
    var count = 0.0;
    var weight = 0.0;
    for (var i = 0; i < 4; i++) {
        let offset = vec2i(i & 1, i >> 1u);
        let near = first + offset;
        if frame.has_history == 0u || !is_inside(near) {
            continue;
        }
        let share = select(1.0 - part, part, offset == vec2i(1));
        let w = share.x * share.y;
        if w <= 0.0 {
            continue;
        }
        let surface = textureLoad(known_surface, near, 0);
        // The camera moves closer or further, so this allows for some change.
        if surface.w <= 0.0 || abs(surface.z - before.w) > 0.05 * before.w + 0.05
            || dot(decode_direction(surface.xy), direction) < 0.8 {
            continue;
        }
        sum += textureLoad(known_part, near, 0) * w;
        count += surface.w * w;
        weight += w;
    }
    let bright = brightness(found.rgb);
    var known = vec4f(found.rgb, bright * bright);
    var frames = 1.0;
    if weight > 0.01 {
        frames = min(count / weight + 1.0, f32(frame.longest));
        known = mix(sum / weight, known, 1.0 / frames);
    }
    textureStore(part_output, pixel, known);
    textureStore(surface_output, pixel, vec4f(normal, distance, frames));
}

// The last blur writes the light that arrives instead, for lighting.wgsl.
fn write_part(pixel: vec2i, part: vec4f) {
    var value = part;
    if gap.y == 1u {
        value = vec4f(part.rgb * textureLoad(whole, pixel, 0).rgb, 1.0);
    }
    textureStore(part_output, pixel, value);
}

// The first blur reads what `accumulate` wrote, and the others what the one before them did.
@compute @workgroup_size(8, 8)
fn smooth_part(@builtin(global_invocation_id) id: vec3u) {
    let pixel = vec2i(id.xy);
    if !is_inside(pixel) {
        return;
    }
    let surface = textureLoad(known_surface, pixel, 0);
    let center = textureLoad(known_part, pixel, 0);
    if surface.w <= 0.0 {
        write_part(pixel, center);
        return;
    }
    let is_first = gap.x == 1u;
    var uncertain = 0.0;
    if is_first {
        // From this pixel's own frames, or from its neighbours while those are few.
        var mean = 0.0;
        var square = 0.0;
        var count = 0.0;
        let reach = select(1, 3, surface.w < 8.0);
        for (var y = -reach; y <= reach; y++) {
            for (var x = -reach; x <= reach; x++) {
                let near = pixel + vec2i(x, y);
                if is_inside(near) && textureLoad(known_surface, near, 0).w > 0.0 {
                    let value = textureLoad(known_part, near, 0);
                    mean += brightness(value.rgb);
                    square += value.a;
                    count += 1.0;
                }
            }
        }
        mean /= count;
        uncertain = max(square / count - mean * mean, 0.0) / surface.w;
    } else {
        uncertain = center.a;
    }
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw,
        frame.slopes.z / surface.z);
    let normal = decode_direction(surface.xy);
    let pixel_size = 2.0 * frame.slopes.y * frame.size.w * surface.z;
    let tolerance = 3.0 * sqrt(uncertain) + 0.01;
    let own = brightness(center.rgb);
    var sum = center.rgb;
    var spread = uncertain;
    var weight = 1.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let near = pixel + vec2i(x, y) * i32(gap.x);
            if (x == 0 && y == 0) || !is_inside(near) {
                continue;
            }
            let other = textureLoad(known_surface, near, 0);
            if other.w <= 0.0 {
                continue;
            }
            let value = textureLoad(known_part, near, 0);
            let place = world_position((vec2f(near) + 0.5) * frame.size.zw,
                frame.slopes.z / other.z);
            let above = abs(dot(place - position, normal));
            let far = length(vec2f(f32(x), f32(y))) * f32(gap.x);
            let kernel = exp(-0.35 * f32(x * x + y * y));
            let w = kernel
                * exp(-above / (pixel_size * far + 1e-4))
                * pow(saturate(dot(decode_direction(other.xy), normal)), 32.0)
                * exp(-abs(brightness(value.rgb) - own) / tolerance);
            let its_own = select(value.a, uncertain, is_first);
            sum += value.rgb * w;
            spread += its_own * w * w;
            weight += w;
        }
    }
    write_part(pixel, vec4f(sum / weight, spread / (weight * weight)));
}
