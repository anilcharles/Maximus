//#use rays
// Follows light through the scene, for the reference pictures and for the editor's viewport while
// it is path tracing. Takes no shortcuts, unless `Paths` asks for them. Far too slow for a game.
// It uses the same materials, lights, sky and fog as the engine, so any difference between the
// pictures comes from the engine's techniques. Only `volumetrics`, `subsurface`, `wind`, `depthoffield`,
// `motionblur`, decals, water and particles show something else than it does.

// The light of every pixel. If Open Image Denoise wants them, then come the colors of all surfaces,
// and then their normals, one picture after the other.
@group(0) @binding(8) var<storage, read_write> total: array<vec4f>;
@group(0) @binding(9) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var<uniform> part: Part;
// For the denoiser: matte and glossy light without the color of the surface that is seen, one
// pixel for each block. a: how far away the surface is, or 0 if it is the sky or glows. If nothing
// needs them, they have a single pixel, and writing past the edge does nothing.
@group(0) @binding(15) var matte_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(16) var glossy_output: texture_storage_2d<rgba16float, write>;
// How much the samples of each pixel differ: the sum of the squared differences of their
// brightness from the average. Only kept while there is a noise threshold.
@group(0) @binding(22) var spread: texture_storage_2d<r32float, read_write>;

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
    noise_threshold: f32,
    minimum_samples: u32,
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
    let f = fresnel(surface, n_v);
    let glossy = max(f.r, max(f.g, f.b));
    let matte = (1.0 - surface.metallic) * max(surface.color.r, max(surface.color.g, surface.color.b));
    let chance = select(clamp(glossy / max(glossy + matte, 1e-6), 0.1, 1.0), 0.0, hit.only_matte);

    var out: Bounce;
    out.glossy = random() < chance;
    if out.glossy {
        let h = frame_of_surface * visible_normal(vec3f(view.xy, n_v), alpha, random2());
        out.direction = reflect(-surface.view, h);
        if dot(surface.normal, out.direction) <= 0.0 {
            return out;
        }
    } else {
        let is_through = surface.translucent > 0.0 && random() < surface.translucent;
        let side = select(surface.normal, -surface.normal, is_through);
        out.direction = cosine_direction(side, random2());
    }
    let n_l = dot(surface.normal, out.direction);
    if n_l <= 0.0 {
        let density = (1.0 - chance) * surface.translucent * -n_l / PI;
        if density > 0.0 {
            out.density = density;
            out.weight = brdf(surface, out.direction) / density;
        }
        return out;
    }
    let h = normalize(out.direction + surface.view);
    let a2 = alpha * alpha;
    let g1 = 2.0 / (n_v + sqrt(a2 + (1.0 - a2) * n_v * n_v));
    let glossy_density = g1 * ggx(saturate(dot(surface.normal, h)), alpha) / 4.0;
    out.density = chance * glossy_density + (1.0 - chance) * (1.0 - surface.translucent) * n_l / PI;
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
    // For Open Image Denoise: the color without light, and the direction or 0 if there is none.
    color: vec3f,
    normal: vec3f,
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
    // After the last bounce, only light straight from the sky and from what glows still counts.
    var is_last = false;
    var hit: Hit;
    for (var i = 0u; ; i++) {
        // Objects that glow by themselves are only seen by the camera. Their lamps are counted by
        // `lamplight`.
        if !trace(origin, direction, select(NOT_GLOWING, EVERYTHING, i == 0u), &hit) {
            if i == 0u {
                let seen = background(direction);
                parts.color = saturate(seen);
                return seen;
            }
            if uses(USE_SKY) {
                let found = limited(carried * sky(direction), i - 1u);
                light += found;
                matte += found * share;
            }
            break;
        }
        // Light from materials that glow. Nothing else looks for it, so it isn't counted twice.
        if i > 0u {
            let found = limited(carried * hit.glow, i - 1u);
            light += found;
            matte += found * share;
        }
        if is_last {
            break;
        }
        if i == 0u {
            first = hit;
            parts.color = saturate(hit.surface.color);
            parts.normal = hit.surface.normal;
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
        if uses(USE_SUN) {
            let found = limited(carried * sunlight(hit), i);
            light += found;
            if i == 0u && any(found > vec3f(0.0)) {
                share = matte_share(hit, found_direction);
            }
            matte += found * share;
        }
        if uses(USE_LIGHTS) {
            let found = limited(carried * lamplight(hit), i);
            light += found;
            if i == 0u && any(found > vec3f(0.0)) {
                share = matte_share(hit, found_direction);
            }
            matte += found * share;
        }
        let next = bounce(hit);
        carried *= next.weight;
        if all(carried == vec3f(0.0)) || !can_leave(hit, next.direction) {
            break;
        }
        direction = next.direction;
        origin = leave(hit, direction);
        if i == 0u {
            share = matte_share(hit, direction);
        }
        lowest_density = min(lowest_density, next.density);
        is_last = i >= part.paths.bounces;
        if next.glossy {
            is_last = is_last || glossy >= part.paths.glossy;
            glossy++;
        } else {
            is_last = is_last || diffuse >= part.paths.diffuse;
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

// How bright the light is on the screen, before tone mapping.
fn exposed(light: vec3f) -> f32 {
    return dot(light, vec3f(0.2126, 0.7152, 0.0722)) * frame.zenith.w;
}

// True if the average of a pixel's samples would hardly change with more of them.
fn is_clean(sum: vec4f, pixel: vec2u) -> bool {
    let threshold = part.paths.noise_threshold;
    if threshold == 0.0 || sum.w < f32(part.paths.minimum_samples) {
        return false;
    }
    let of_average = textureLoad(spread, pixel).r / (sum.w * (sum.w - 1.0));
    // The same difference shows more in the dark than in the light.
    return sqrt(of_average / (exposed(sum.rgb / sum.w) + 0.01)) <= threshold;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2u(frame.size.xy);
    let pixel = vec2u(0u, part.first_row) + id.xy * part.block;
    if any(pixel >= size) {
        return;
    }
    let index = pixel.y * size.x + pixel.x;
    // Previews have numbers of their own, far above those of real samples.
    if part.block == 1u && frame.sample > 0u && frame.sample < (1u << 31u)
        && is_clean(total[index], pixel) {
        // Nothing new, which the denoiser is told by a distance of 0.
        textureStore(matte_output, pixel, vec4f(0.0));
        textureStore(output, pixel, vec4f(total[index].rgb / total[index].w, 1.0));
        return;
    }
    seed_random(pixel, frame.sample ^ (part.paths.seed * 0x9e3779b9u));
    let uv = (vec2f(pixel) + random2() * f32(part.block)) * frame.size.zw;
    let direction = normalize(world_position(uv, 0.5) - frame.camera_position.xyz);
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
    var old = vec4f(0.0);
    if frame.sample > 0u {
        old = total[index];
    }
    let found = sum.rgb;
    sum += old;
    if part.paths.noise_threshold > 0.0 {
        var differences = 0.0;
        if old.w > 0.0 {
            // As described by Welford, which stays exact with many samples.
            let x = exposed(found);
            differences = textureLoad(spread, pixel).r
                + (x - exposed(old.rgb / old.w)) * (x - exposed(sum.rgb / sum.w));
        }
        textureStore(spread, pixel, vec4f(differences));
    }
    total[index] = sum;
    let pixels = size.x * size.y;
    if arrayLength(&total) >= 3u * pixels {
        var color = vec4f(parts.color, 1.0);
        var normal = vec4f(parts.normal, 1.0);
        if frame.sample > 0u {
            color += total[pixels + index];
            normal += total[2u * pixels + index];
        }
        total[pixels + index] = color;
        total[2u * pixels + index] = normal;
    }
    textureStore(output, pixel, vec4f(sum.rgb / sum.w, 1.0));
}
