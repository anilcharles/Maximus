//#use rays
// Follows light through the scene, for the reference pictures and for the editor's viewport while
// it is path tracing. Takes no shortcuts, unless `Paths` asks for them. Far too slow for a game.
// It uses the same materials, lights, sky and fog as the engine, so any difference between the
// pictures comes from the engine's techniques.

@group(0) @binding(8) var<storage, read_write> total: array<vec4f>;
@group(0) @binding(9) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var<uniform> part: Part;
// For the denoiser: matte and glossy light without the color of the surface that is seen, one
// pixel for each block. a: how far away the surface is, or 0 if it is the sky or glows. If nothing
// needs them, they have a single pixel, and writing past the edge does nothing.
@group(0) @binding(15) var matte_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(16) var glossy_output: texture_storage_2d<rgba16float, write>;

// Must match `Part` in reference.rs.
struct Part {
    // The row of pixels to start at.
    first_row: u32,
    // Follows one path for each block of this many pixels on a side.
    block: u32,
    @align(16) paths: Paths,
}

// Must match `PathUniform` in path_settings.rs, which explains them.
struct Paths {
    seed: u32,
    bounces: u32,
    diffuse: u32,
    glossy: u32,
    caustics: u32,
    filter_glossy: f32,
    direct_limit: f32,
    indirect_limit: f32,
}

struct Bounce {
    direction: vec3f,
    weight: vec3f,
    density: f32,
    glossy: bool,
}

// Picks where the light came from, either as if the surface were matte or as if it were glossy.
fn bounce(hit: Hit) -> Bounce {
    let surface = hit.surface;
    let frame_of_surface = basis(surface.normal);
    let alpha = ggx_alpha(surface.roughness);
    let view = surface.view * frame_of_surface;
    let n_v = max(view.z, 1e-4);
    let f = fresnel(reflectance(surface), n_v);
    let glossy = max(f.r, max(f.g, f.b));
    let matte = (1.0 - surface.metallic) * max(surface.color.r, max(surface.color.g, surface.color.b));
    let chance = select(clamp(glossy / (glossy + matte), 0.1, 1.0), 0.0, hit.only_matte);

    var out: Bounce;
    out.glossy = random() < chance;
    if out.glossy {
        let h = frame_of_surface * visible_normal(vec3f(view.xy, n_v), alpha, random2());
        out.direction = reflect(-surface.view, h);
    } else {
        out.direction = cosine_direction(surface.normal, random2());
    }
    let n_l = dot(surface.normal, out.direction);
    if n_l <= 0.0 {
        return out;
    }
    let h = normalize(out.direction + surface.view);
    let a2 = alpha * alpha;
    let g1 = 2.0 / (n_v + sqrt(a2 + (1.0 - a2) * n_v * n_v));
    let glossy_density = g1 * ggx(saturate(dot(surface.normal, h)), alpha) / 4.0;
    out.density = chance * glossy_density + (1.0 - chance) * n_l / PI;
    out.weight = reflected(hit, out.direction) / out.density;
    return out;
}

// Keeps one path from adding more light than is allowed. `bounces` is how many it made before.
fn limited(light: vec3f, bounces: u32) -> vec3f {
    let limit = select(part.paths.indirect_limit, part.paths.direct_limit, bounces == 0u);
    let sum = light.r + light.g + light.b;
    // As in Cycles, the limit is for the average of the three colors.
    if limit > 0.0 && sum > 3.0 * limit {
        return light * (3.0 * limit / sum);
    }
    return light;
}

// The light of the last path, for the denoiser.
struct Parts {
    matte: vec3f,
    glossy: vec3f,
    distance: f32,
}
var<private> parts: Parts;

fn follow(start: vec3f, start_direction: vec3f) -> vec3f {
    var origin = start;
    var direction = start_direction;
    var carried = vec3f(1.0);
    var light = vec3f(0.0);
    var first: Hit;
    // The matte part of `light`, as the surface that is seen sends it on.
    var matte = vec3f(0.0);
    var share = vec3f(0.0);
    var diffuse = 0u;
    var glossy = 0u;
    // How little is known about where the path went, from its most blurred bounce.
    var lowest_density = 1.0e30;
    // After the last bounce, only light straight from the sky still counts.
    var only_sky = false;
    var hit: Hit;
    for (var i = 0u; ; i++) {
        // Glowing things are only seen by the camera. Their lamps are counted by `lamplight`.
        if !trace(origin, direction, select(NOT_GLOWING, EVERYTHING, i == 0u), &hit) {
            if i == 0u {
                return sky(direction);
            }
            if uses(USE_SKY) {
                let found = limited(carried * sky(direction), i - 1u);
                light += found;
                matte += found * share;
            }
            break;
        }
        if only_sky {
            break;
        }
        if i == 0u {
            first = hit;
            if hit.emission > 0.0 {
                return fog(hit.surface.color * hit.emission, start_direction, hit.distance);
            }
            light += hit.glow;
        }
        hit.only_matte = diffuse > 0u && part.paths.caustics == 0u;
        let blur = part.paths.filter_glossy;
        if blur > 0.0 && lowest_density < blur {
            let least = sqrt(1.0 - lowest_density / blur) * 0.5;
            hit.surface.roughness = max(hit.surface.roughness, sqrt(least));
        }
        origin = leave(hit);
        if uses(USE_SUN) {
            let found = limited(carried * sunlight(hit, origin), i);
            light += found;
            if i == 0u && any(found > vec3f(0.0)) {
                share = matte_share(hit, found_direction);
            }
            matte += found * share;
        }
        if uses(USE_LIGHTS) {
            let found = limited(carried * lamplight(hit, origin), i);
            light += found;
            if i == 0u && any(found > vec3f(0.0)) {
                share = matte_share(hit, found_direction);
            }
            matte += found * share;
        }
        let next = bounce(hit);
        carried *= next.weight;
        if all(carried == vec3f(0.0)) || dot(next.direction, hit.flat_normal) <= 0.0 {
            break;
        }
        direction = next.direction;
        if i == 0u {
            share = matte_share(hit, direction);
        }
        lowest_density = min(lowest_density, next.density);
        only_sky = i >= part.paths.bounces;
        if next.glossy {
            only_sky = only_sky || glossy >= part.paths.glossy;
            glossy++;
        } else {
            only_sky = only_sky || diffuse >= part.paths.diffuse;
            diffuse++;
        }
        // Stop some of the paths that no longer matter, and count the rest for more.
        if i >= 3u {
            let keep = clamp(max(carried.r, max(carried.g, carried.b)), 0.05, 1.0);
            if random() >= keep {
                break;
            }
            carried /= keep;
        }
    }
    parts.matte = matte / matte_color(first.surface);
    // Glow has no noise, and may have a sharp pattern, so the denoiser adds it by itself.
    parts.glossy = max(light - matte - first.glow, vec3f(0.0)) / glossy_color(first.surface);
    parts.distance = -(frame.view * vec4f(first.surface.position, 1.0)).z;
    return fog(light, start_direction, first.distance);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2u(frame.size.xy);
    let pixel = vec2u(0u, part.first_row) + id.xy * part.block;
    if any(pixel >= size) {
        return;
    }
    seed_random(pixel, frame.sample ^ (part.paths.seed * 0x9e3779b9u));
    let uv = (vec2f(pixel) + random2() * f32(part.block)) * frame.size.zw;
    let direction = normalize(world_position(uv, 0.5) - frame.camera_position.xyz);
    let index = pixel.y * size.x + pixel.x;
    var sum = vec4f(follow(frame.camera_position.xyz, direction), 1.0);
    // More doesn't fit into 16 bits.
    let place = pixel / part.block;
    textureStore(matte_output, place, vec4f(min(parts.matte, vec3f(6e4)), parts.distance));
    textureStore(glossy_output, place, vec4f(min(parts.glossy, vec3f(6e4)), 1.0));
    if part.block > 1u {
        // Only a preview, so it isn't counted in the total. Writing past the edge does nothing.
        for (var i = 0u; i < part.block * part.block; i++) {
            let place = pixel + vec2u(i % part.block, i / part.block);
            textureStore(output, place, vec4f(sum.rgb, 1.0));
        }
        return;
    }
    if frame.sample > 0u {
        sum += total[index];
    }
    total[index] = sum;
    textureStore(output, pixel, vec4f(sum.rgb / sum.w, 1.0));
}
