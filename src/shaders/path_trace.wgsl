enable wgpu_ray_query;
//#body
// Follows light through the scene, for the reference pictures and for the editor's viewport while
// it is path tracing. Takes no shortcuts, unless `Paths` asks for them. Far too slow for a game.
// It uses the same materials, lights, sky and fog as the engine, so any difference between the
// pictures comes from the engine's techniques.

@group(0) @binding(1) var world: acceleration_structure;
@group(0) @binding(2) var<storage, read> objects: array<Object>;
@group(0) @binding(3) var<storage, read> materials: array<Material>;
@group(0) @binding(4) var<storage, read> meshes: array<vec2u>;
@group(0) @binding(5) var<storage, read> vertices: array<f32>;
@group(0) @binding(6) var<storage, read> indices: array<u32>;
@group(0) @binding(7) var<storage, read> lights: array<Light>;
@group(0) @binding(8) var<storage, read_write> total: array<vec4f>;
@group(0) @binding(9) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var<uniform> part: Part;
@group(0) @binding(11) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(12) var colors: texture_2d_array<f32>;
@group(0) @binding(13) var values: texture_2d_array<f32>;
@group(0) @binding(14) var image_sampler: sampler;
@group(0) @binding(17) var<storage, read> parameters: array<vec4f>;
// For the denoiser: matte and glossy light without the color of the surface that is seen, one
// pixel for each block. a: how far away the surface is, or 0 if it is the sky or glows. If nothing
// needs them, they have a single pixel, and writing past the edge does nothing.
@group(0) @binding(15) var matte_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(16) var glossy_output: texture_storage_2d<rgba16float, write>;
// How much the samples of each pixel differ: the sum of the squared differences of their
// brightness from the average. Only kept while there is a noise threshold.
@group(0) @binding(18) var spread: texture_storage_2d<r32float, read_write>;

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

// Must match the masks in reference.rs.
const EVERYTHING = 0xffu;
const NOT_GLOWING = 1u;

struct Hit {
    surface: Surface,
    // The triangle's own direction, on the side the ray came from.
    flat_normal: vec3f,
    distance: f32,
    emission: f32,
    // Light that it gives off, in addition to what it reflects.
    glow: vec3f,
    // Without its reflections, which would be caustics.
    only_matte: bool,
}

fn load_vertex(index: u32, offset: u32) -> vec3f {
    let i = index * 6u + offset;
    return vec3f(vertices[i], vertices[i + 1u], vertices[i + 2u]);
}

// The places of a triangle's corners in `vertices` and `uvs`.
fn corners(mesh: vec2u, triangle: u32) -> vec3u {
    let first = mesh.x + triangle * 3u;
    return vec3u(indices[first], indices[first + 1u], indices[first + 2u]) + mesh.y;
}

// Many samples of the largest images look better than smaller ones, so nothing moves within a pixel.
fn graph_place(uv: vec2f, position: vec3f, normal: vec3f, view: vec3f) -> GraphPlace {
    var place: GraphPlace;
    place.uv = uv;
    place.position = position;
    place.normal = normal;
    place.view = view;
    place.time = frame.jitter.z;
    return place;
}

// Rays go through the parts of a triangle that are cut out. Only things with such parts ask.
fn is_solid(found: RayIntersection) -> bool {
    let object = objects[found.instance_custom_data];
    let material = materials[object.material];
    let image = material.images.x & 0xffffu;
    let corner = corners(meshes[object.mesh], found.primitive_index);
    let w = vec3f(1.0 - found.barycentrics.x - found.barycentrics.y, found.barycentrics);
    if material.graph != 0u {
        let normal = load_vertex(corner.x, 3u) * w.x
            + load_vertex(corner.y, 3u) * w.y + load_vertex(corner.z, 3u) * w.z;
        let position = load_vertex(corner.x, 0u) * w.x
            + load_vertex(corner.y, 0u) * w.y + load_vertex(corner.z, 0u) * w.z;
        let uv = uvs[corner.x] * w.x + uvs[corner.y] * w.y + uvs[corner.z] * w.z;
        let seen = image_place(object, uv, position, normal);
        // As in shadow.wgsl.
        let place = transform_point(object.model, position);
        let to_camera = normalize(frame.camera_position.xyz - place);
        let own = normalize(transform_normal(object.model, normal));
        let side = select(-1.0, 1.0, dot(own, to_camera) >= 0.0);
        return graph_is_solid(
            material.graph, material.parameters, graph_place(seen, place, own * side, to_camera));
    }
    if image == 0u {
        return true;
    }
    let uv = uvs[corner.x] * w.x + uvs[corner.y] * w.y + uvs[corner.z] * w.z;
    return textureSampleLevel(colors, image_sampler, uv, image - 1u, 0.0).a >= cutoff(material);
}

fn trace(origin: vec3f, direction: vec3f, mask: u32, hit: ptr<function, Hit>) -> bool {
    var query: ray_query;
    rayQueryInitialize(&query, world, RayDesc(0u, mask, 0.0, 1.0e5, origin, direction));
    while rayQueryProceed(&query) {
        if is_solid(rayQueryGetCandidateIntersection(&query)) {
            rayQueryConfirmIntersection(&query);
        }
    }
    let found = rayQueryGetCommittedIntersection(&query);
    if found.kind == RAY_QUERY_INTERSECTION_NONE {
        return false;
    }
    let object = objects[found.instance_custom_data];
    let material = materials[object.material];
    // x: the first index, y: the first vertex
    let corner = corners(meshes[object.mesh], found.primitive_index);
    let a = corner.x;
    let b = corner.y;
    let c = corner.z;
    let pa = transform_point(object.model, load_vertex(a, 0u));
    let pb = transform_point(object.model, load_vertex(b, 0u));
    let pc = transform_point(object.model, load_vertex(c, 0u));
    let w = found.barycentrics;
    let normal = load_vertex(a, 3u) * (1.0 - w.x - w.y)
        + load_vertex(b, 3u) * w.x + load_vertex(c, 3u) * w.y;
    var flat_normal = normalize(cross(pb - pa, pc - pa));
    let side = select(1.0, -1.0, dot(flat_normal, direction) > 0.0);

    (*hit).flat_normal = flat_normal * side;
    (*hit).distance = found.t;
    (*hit).emission = material.emission;
    (*hit).surface.position = pa * (1.0 - w.x - w.y) + pb * w.x + pc * w.y;
    (*hit).surface.normal = normalize(transform_normal(object.model, normal)) * side;
    (*hit).surface.view = -direction;
    (*hit).surface.color = material.color;
    (*hit).surface.roughness = material.roughness;
    (*hit).surface.metallic = material.metallic;
    (*hit).surface.translucent = translucency(material);
    (*hit).surface.dull = material.dull;
    (*hit).glow = vec3f(0.0);
    if material.graph != 0u || any(material.images != vec2u(0u)) {
        let uv_a = image_place(object, uvs[a], load_vertex(a, 0u), load_vertex(a, 3u));
        let uv_x = image_place(object, uvs[b], load_vertex(b, 0u), load_vertex(b, 3u)) - uv_a;
        let uv_y = image_place(object, uvs[c], load_vertex(c, 0u), load_vertex(c, 3u)) - uv_a;
        let place = Place(uv_a + uv_x * w.x + uv_y * w.y, uv_x, uv_y, pb - pa, pc - pa);
        if material.graph != 0u {
            let normal = (*hit).surface.normal;
            let made = run_graph(
                material.graph, material.parameters,
                graph_place(place.uv, (*hit).surface.position, normal, -direction));
            (*hit).surface.color = saturate(made.color);
            (*hit).surface.roughness = clamp(made.roughness, 0.03, 1.0);
            (*hit).surface.metallic = saturate(made.metallic);
            (*hit).emission = select(0.0, 1.0, made.is_flat);
            (*hit).glow = max(made.glow, vec3f(0.0));
            let bump = normalize(vec3f(made.normal.xy, max(made.normal.z, 0.001)));
            (*hit).surface.normal = bumpy_normal(normal, bump.xy * 0.5 + 0.5, place);
            return true;
        }
        // Many samples of the largest images look better than smaller ones.
        (*hit).surface = add_images(
            (*hit).surface, material, place, mat2x2f(), colors, values, image_sampler);
    }
    return true;
}

fn blocked(origin: vec3f, direction: vec3f, distance: f32) -> bool {
    var query: ray_query;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT;
    rayQueryInitialize(&query, world, RayDesc(flags, NOT_GLOWING, 0.0, distance, origin, direction));
    while rayQueryProceed(&query) {
        if is_solid(rayQueryGetCandidateIntersection(&query)) {
            rayQueryConfirmIntersection(&query);
        }
    }
    return rayQueryGetCommittedIntersection(&query).kind != RAY_QUERY_INTERSECTION_NONE;
}

// If light can leave a surface in a direction. Only thin things let it through.
fn can_leave(hit: Hit, direction: vec3f) -> bool {
    return hit.surface.translucent > 0.0 || dot(hit.flat_normal, direction) > 0.0;
}

// Just off the surface, on the side of `direction`, so that a ray doesn't hit where it starts.
fn leave(hit: Hit, direction: vec3f) -> vec3f {
    let p = abs(hit.surface.position);
    let side = select(-1.0, 1.0, dot(hit.flat_normal, direction) > 0.0);
    return hit.surface.position + hit.flat_normal * side * (2e-4 + 2e-6 * max(p.x, max(p.y, p.z)));
}

// How much light from `light` goes on to where the ray came from, including the cosine.
fn reflected(hit: Hit, light: vec3f) -> vec3f {
    if !hit.only_matte {
        return brdf(hit.surface, light);
    }
    let surface = hit.surface;
    let n_l = dot(surface.normal, light);
    if n_l <= 0.0 {
        // Light that shines through is always matte.
        return brdf(surface, light);
    }
    let f = fresnel(surface, saturate(dot(surface.view, normalize(light + surface.view))));
    return (1.0 - f) * (1.0 - surface.metallic) * surface.color / PI
        * (1.0 - surface.translucent) * n_l;
}

// How much of the light from `light` that a surface sends on is matte, not glossy.
fn matte_share(hit: Hit, light: vec3f) -> vec3f {
    var matte = hit;
    matte.only_matte = true;
    return saturate(reflected(matte, light) / max(reflected(hit, light), vec3f(1e-9)));
}

// Where the light came from that `sunlight` or `lamplight` found last.
var<private> found_direction: vec3f;

fn sunlight(hit: Hit) -> vec3f {
    // Anywhere on the sun's disc.
    let u = random2();
    let radius = sqrt(u.x) * frame.sun_direction.w;
    let around = vec2f(cos(u.y * 2.0 * PI), sin(u.y * 2.0 * PI)) * radius;
    let direction = normalize(basis(frame.sun_direction.xyz) * vec3f(around, 1.0));
    found_direction = direction;
    let light = reflected(hit, direction) * frame.sun_color.rgb;
    if all(light == vec3f(0.0)) || !can_leave(hit, direction)
        || blocked(leave(hit, direction), direction, 1.0e5) {
        return vec3f(0.0);
    }
    return light;
}

// Picks one lamp, more often if it would add more light.
fn lamplight(hit: Hit) -> vec3f {
    var sum = 0.0;
    var chosen = vec3f(0.0);
    var chosen_weight = 0.0;
    var chosen_position = vec3f(0.0);
    for (var i = 0u; i < frame.light_count; i++) {
        let to_light = lights[i].position - hit.surface.position;
        let distance = length(to_light);
        if distance >= lights[i].range {
            continue;
        }
        let light = reflected(hit, to_light / distance)
            * lights[i].color * falloff(distance, lights[i].range);
        let weight = light.r + light.g + light.b;
        sum += weight;
        if weight > 0.0 && random() * sum < weight {
            chosen = light;
            chosen_weight = weight;
            chosen_position = lights[i].position;
        }
    }
    if chosen_weight == 0.0 {
        return vec3f(0.0);
    }
    found_direction = normalize(chosen_position - hit.surface.position);
    let origin = leave(hit, found_direction);
    let to_light = chosen_position - origin;
    let distance = length(to_light);
    if !can_leave(hit, to_light) || blocked(origin, to_light / distance, distance) {
        return vec3f(0.0);
    }
    return chosen * sum / chosen_weight;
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
                return background(direction);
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
    textureStore(output, pixel, vec4f(sum.rgb / sum.w, 1.0));
}
