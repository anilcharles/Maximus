//#use rays
// Follows light through the scene without shortcuts, for the reference pictures and for the
// editor's viewport while it is path tracing. Far too slow for a game.
// It uses the same materials, lights, sky and fog as the engine, so any difference between the
// pictures comes from the engine's techniques.

@group(0) @binding(8) var<storage, read_write> total: array<vec4f>;
@group(0) @binding(9) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var<uniform> part: Part;

// Must match `Part` in reference.rs.
struct Part {
    // The row of pixels to start at.
    first_row: u32,
    // Follows one path for each block of this many pixels on a side.
    block: u32,
}

const BOUNCES = 8u;

struct Bounce {
    direction: vec3f,
    weight: vec3f,
}

// Picks where the light came from, either as if the surface were matte or as if it were glossy.
fn bounce(surface: Surface) -> Bounce {
    let frame_of_surface = basis(surface.normal);
    let alpha = ggx_alpha(surface.roughness);
    let view = surface.view * frame_of_surface;
    let n_v = max(view.z, 1e-4);
    let f = fresnel(reflectance(surface), n_v);
    let glossy = max(f.r, max(f.g, f.b));
    let matte = (1.0 - surface.metallic) * max(surface.color.r, max(surface.color.g, surface.color.b));
    let chance = clamp(glossy / (glossy + matte), 0.1, 1.0);

    var out: Bounce;
    if random() < chance {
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
    let density = chance * glossy_density + (1.0 - chance) * n_l / PI;
    out.weight = brdf(surface, out.direction) / density;
    return out;
}

fn follow(start: vec3f, start_direction: vec3f) -> vec3f {
    var origin = start;
    var direction = start_direction;
    var carried = vec3f(1.0);
    var light = vec3f(0.0);
    var first_distance = 0.0;
    var hit: Hit;
    for (var i = 0u; i <= BOUNCES; i++) {
        // Glowing things are only seen by the camera. Their lamps are counted by `lamplight`.
        if !trace(origin, direction, select(NOT_GLOWING, EVERYTHING, i == 0u), &hit) {
            if uses(USE_SKY) || i == 0u {
                light += carried * sky(direction);
            }
            if i == 0u {
                return light;
            }
            break;
        }
        if i == 0u {
            first_distance = hit.distance;
            if hit.emission > 0.0 {
                light = hit.surface.color * hit.emission;
                break;
            }
        }
        origin = leave(hit);
        if uses(USE_SUN) {
            light += carried * sunlight(hit, origin);
        }
        if uses(USE_LIGHTS) {
            light += carried * lamplight(hit, origin);
        }
        let next = bounce(hit.surface);
        carried *= next.weight;
        if all(carried == vec3f(0.0)) || dot(next.direction, hit.flat_normal) <= 0.0 {
            break;
        }
        direction = next.direction;
        // Stop some of the paths that no longer matter, and count the rest for more.
        if i >= 3u {
            let keep = clamp(max(carried.r, max(carried.g, carried.b)), 0.05, 1.0);
            if random() >= keep {
                break;
            }
            carried /= keep;
        }
    }
    return fog(light, start_direction, first_distance);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2u(frame.size.xy);
    let pixel = vec2u(0u, part.first_row) + id.xy * part.block;
    if any(pixel >= size) {
        return;
    }
    seed_random(pixel, frame.sample);
    let uv = (vec2f(pixel) + random2() * f32(part.block)) * frame.size.zw;
    let direction = normalize(world_position(uv, 0.5) - frame.camera_position.xyz);
    let index = pixel.y * size.x + pixel.x;
    var sum = vec4f(follow(frame.camera_position.xyz, direction), 1.0);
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
