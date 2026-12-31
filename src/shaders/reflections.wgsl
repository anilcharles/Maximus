// What surfaces mirror of the rest of the picture. Rays are followed across the depth of this
// picture, and what they hit is looked up in the previous one, which is already lit.
//
// The steps between hits are from "Hi-Z Screen-Space Cone-Traced Reflections" (Uludag, 2014) and
// "Stochastic Screen Space Reflections" (AMD FidelityFX): where nothing is in the way for many
// pixels, a ray crosses all of them at once.

@group(0) @binding(1) var depth_texture: texture_depth_2d;
@group(0) @binding(2) var normal_texture: texture_2d<f32>;
@group(0) @binding(3) var motion_texture: texture_2d<f32>;
// The closest depth of 1, 2 x 2, 4 x 4 pixels and so on.
@group(0) @binding(4) var closest: texture_2d<f32>;
// The previous picture, and smaller and smaller versions of it. What glows is left out: a = 0.
@group(0) @binding(5) var history: texture_2d<f32>;
@group(0) @binding(6) var linear_sampler: sampler;
@group(0) @binding(7) var output: texture_storage_2d<rgba16float, write>;

@group(0) @binding(8) var larger_depth: texture_2d<f32>;
@group(0) @binding(9) var smaller_depth: texture_storage_2d<r32float, write>;
@group(0) @binding(10) var larger_color: texture_2d<f32>;
@group(0) @binding(11) var smaller_color: texture_storage_2d<rgba16float, write>;

// How many cells a ray visits before it gives up.
const MOST_STEPS = 96u;
// Rougher surfaces only mirror a blur, which the probes and the sky know as well. Between the two
// numbers, one turns into the other.
const ROUGH = vec2f(0.45, 0.65);
// What is seen in the outer part of the picture fades out, because what is beyond is not known.
const EDGE = 0.1;

@compute @workgroup_size(8, 8)
fn start_depth(@builtin(global_invocation_id) id: vec3u) {
    // The first version is made larger than the picture, so that every cell has four parts.
    var depth = 0.0;
    if all(id.xy < textureDimensions(depth_texture)) {
        depth = textureLoad(depth_texture, id.xy, 0);
    }
    textureStore(smaller_depth, id.xy, vec4f(depth));
}

@compute @workgroup_size(8, 8)
fn shrink_depth(@builtin(global_invocation_id) id: vec3u) {
    let first = id.xy * 2u;
    let a = textureLoad(larger_depth, first, 0).r;
    let b = textureLoad(larger_depth, first + vec2u(1u, 0u), 0).r;
    let c = textureLoad(larger_depth, first + vec2u(0u, 1u), 0).r;
    let d = textureLoad(larger_depth, first + vec2u(1u, 1u), 0).r;
    textureStore(smaller_depth, id.xy, vec4f(max(max(a, b), max(c, d))));
}

// Rays don't see what glows, because it stands for a lamp, and lamps already have a highlight. The
// path tracer does the same.
@compute @workgroup_size(8, 8)
fn start_color(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(smaller_color)) {
        return;
    }
    let color = textureLoad(larger_color, id.xy, 0).rgb;
    let glows = textureLoad(normal_texture, id.xy, 0).w > 0.0;
    textureStore(smaller_color, id.xy, select(vec4f(min(color, vec3f(6.0e4)), 1.0), vec4f(0.0), glows));
}

@compute @workgroup_size(8, 8)
fn shrink_color(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(smaller_color);
    if any(id.xy >= size) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    let color = textureSampleLevel(larger_color, linear_sampler, uv, 0.0);
    textureStore(smaller_color, id.xy, color);
}

// A place in the picture. xy: in pixels, z: the depth.
fn project(position: vec3f) -> vec3f {
    let clip = frame.view_projection * vec4f(position, 1.0);
    let place = clip.xyz / clip.w;
    return vec3f((place.xy * vec2f(0.5, -0.5) + 0.5) * frame.size.xy, place.z);
}

struct Found {
    place: vec3f,
    hit: bool,
}

// Follows a straight line through the picture until it is behind something.
fn follow(start: vec3f, along: vec3f) -> Found {
    let last_level = i32(textureNumLevels(closest)) - 1;
    // Never zero, so that everything can be divided by it.
    let way = select(along, vec3f(1e-6), abs(along) < vec3f(1e-6));
    let direction = vec3f(way.xy, along.z);
    let ahead = step(vec2f(0.0), direction.xy);
    // A little beyond the edge of a cell, to be in the next one.
    let beyond = (ahead * 2.0 - 1.0) * 0.004;
    // Leaves the pixel where it starts.
    let out = (floor(start.xy) + ahead + beyond - start.xy) / direction.xy;
    var t = min(out.x, out.y);
    var level = 0;
    for (var i = 0u; i < MOST_STEPS; i++) {
        let place = start + direction * t;
        if any(place.xy < vec2f(0.0)) || any(place.xy >= frame.size.xy) || place.z <= 0.0 {
            return Found(place, false);
        }
        let cell_size = f32(1u << u32(level));
        let cell = floor(place.xy / cell_size);
        let surface = textureLoad(closest, vec2u(cell), level).r;
        let edges = ((cell + ahead) * cell_size + beyond - start.xy) / direction.xy;
        let next = max(min(edges.x, edges.y), t);
        // Depth is reversed, so what is closer has more of it.
        if place.z > surface {
            var reached = 1.0e9;
            // The sky is never reached.
            if direction.z < 0.0 && surface > 0.0 {
                reached = (surface - start.z) / direction.z;
            }
            if reached < next {
                t = max(t, reached);
                if level == 0 {
                    return Found(start + direction * t, true);
                }
                level--;
            } else {
                t = next;
                level = min(level + 1, last_level);
            }
        } else if level > 0 {
            level--;
        } else {
            // Behind it. The picture doesn't say how thick it is, so this is a guess.
            let distance = view_distance(surface);
            if view_distance(place.z) - distance < 0.05 + 0.02 * distance {
                return Found(place, true);
            }
            t = next;
        }
    }
    return Found(vec3f(0.0), false);
}

// rgb: what is mirrored, a: how much of it is known
fn mirrored(pixel: vec2u) -> vec4f {
    let depth = textureLoad(depth_texture, pixel, 0);
    let surface = textureLoad(normal_texture, pixel, 0);
    // Not the sky, not what only glows, and nothing rough.
    if frame.has_history == 0u || depth == 0.0 || surface.w > 0.0 || surface.z >= ROUGH.y {
        return vec4f(0.0);
    }
    let position = world_position((vec2f(pixel) + 0.5) * frame.size.zw, depth);
    let normal = decode_direction(surface.xy);
    let to_surface = position - frame.camera_position.xyz;
    let distance = length(to_surface);
    let direction = reflect(to_surface / distance, normal);
    let start_position = position + normal * (0.002 * distance);
    let start = project(start_position);
    // Half as far as the camera is, so the other end can't be behind the camera.
    let end = project(start_position + direction * (0.5 * view_distance(depth)));
    let found = follow(start, end - start);
    if !found.hit {
        return vec4f(0.0);
    }
    let hit_pixel = vec2u(found.place.xy);
    let hit = textureLoad(normal_texture, hit_pixel, 0);
    // It glows, or it would show the other side.
    if hit.w > 0.0 || dot(decode_direction(hit.xy), direction) > 0.0 {
        return vec4f(0.0);
    }
    let uv = found.place.xy * frame.size.zw;
    let before = uv + (frame.previous_jitter.xy - frame.jitter.xy) * vec2f(0.5, -0.5)
        - textureLoad(motion_texture, hit_pixel, 0).xy;
    let inside = min(min(uv, 1.0 - uv), min(before, 1.0 - before));
    let edge = saturate(inside / EDGE);
    let known = edge.x * edge.y * (1.0 - smoothstep(ROUGH.x, ROUGH.y, surface.z));
    if known <= 0.0 {
        return vec4f(0.0);
    }
    // A rough surface mirrors a cone, which is as wide as this many pixels where it hits.
    let across = length(found.place.xy - start.xy) * ggx_alpha(surface.z) * 1.5;
    let level = log2(max(across, 1.0));
    let color = textureSampleLevel(history, linear_sampler, before, level);
    return vec4f(color.rgb / max(color.a, 1e-3), known * color.a);
}

@compute @workgroup_size(8, 8)
fn follow_rays(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(frame.size.xy)) {
        return;
    }
    textureStore(output, id.xy, mirrored(id.xy));
}
