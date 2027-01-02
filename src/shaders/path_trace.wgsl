//#use rays
// Follows light through the scene, for the reference pictures and for the editor's viewport while
// it is path tracing. Takes no shortcuts, unless `Paths` or the method asks for them. Far too slow for a game.
// It uses the same materials, lights, sky and fog as the engine, so any difference between the
// pictures comes from the engine's techniques. Only `volumetrics`, `wind`, `depthoffield`,
// `motionblur`, decals and water show something else than it does.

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
    // For methods that remember: which half of their memory to write.
    half: u32,
    // `block` when the other half was written, or 0 if it can't be used.
    previous_block: u32,
    @align(16) paths: Paths,
    // From the world to the screen when the other half was written, and back.
    previous: mat4x4f,
    previous_inverse: mat4x4f,
    // The most paths that shared light can stand for. With 0, nothing is shared.
    reuse: u32,
    // After how many paths a place starts to forget what it learned.
    most: u32,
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

// How often `bounce` follows light as if the surface were glossy.
fn glossy_chance(hit: Hit) -> f32 {
    let surface = hit.surface;
    if hit.only_glossy {
        return 1.0;
    }
    let f = fresnel(surface, max(dot(surface.normal, surface.view), 1e-4));
    let glossy = max(f.r, max(f.g, f.b));
    let matte = (1.0 - surface.metallic) * max(surface.color.r, max(surface.color.g, surface.color.b));
    return select(clamp(glossy / max(glossy + matte, 1e-6), 0.1, 1.0), 0.0, hit.only_matte);
}

// How often `special_bounce` picks clear varnish, what is glossy below it, and what is matte.
fn special_chances(hit: Hit) -> vec3f {
    let surface = hit.surface;
    let below = glossy_chance(hit);
    if hit.only_matte {
        return vec3f(0.0, 0.0, 1.0);
    }
    let n_v = max(dot(surface.normal, surface.view), 1e-4);
    var varnish = 0.0;
    if surface.coat > 0.0 {
        varnish = clamp(coat_fresnel(surface, n_v), 0.15, 0.8);
    }
    // Fuzz sends light everywhere, which is found best as if it were matte.
    let glossy = select(below * (1.0 - surface.fuzz), 0.5, hit.only_glossy && surface.fuzz > 0.0);
    return vec3f(varnish, (1.0 - varnish) * vec2f(glossy, 1.0 - glossy));
}

fn special_density(hit: Hit, direction: vec3f) -> f32 {
    let surface = hit.surface;
    let chances = special_chances(hit);
    let n_l = dot(surface.normal, direction);
    if n_l <= 0.0 {
        return chances.z * surface.translucent * -n_l / PI;
    }
    let axes = brushed_basis(surface);
    let n_v = max(dot(surface.normal, surface.view), 1e-4);
    let view = vec3f((surface.view * axes).xy, n_v);
    let h = normalize(direction + surface.view) * axes;
    let alpha = brushed_alpha(surface);
    // Half of what light and view both have, for light that is not known.
    let one_way = 2.0 / (n_v + length(vec3f(alpha * view.xy, n_v)));
    let below = one_way * brushed_ggx(h, alpha) / 4.0;
    let coat = ggx_alpha(surface.coat_roughness);
    let coat_way = 2.0 / (n_v + length(vec3f(coat * view.xy, n_v)));
    var varnish = 0.0;
    if chances.x > 0.0 {
        varnish = coat_way * ggx(saturate(h.z), coat) / 4.0;
    }
    return chances.x * varnish + chances.y * below
        + chances.z * (1.0 - surface.translucent) * n_l / PI;
}

// `bounce` for a surface with brushed lines, varnish or fuzz.
fn special_bounce(hit: Hit) -> Bounce {
    let surface = hit.surface;
    let chances = special_chances(hit);
    let axes = brushed_basis(surface);
    let view = vec3f((surface.view * axes).xy, max(dot(surface.normal, surface.view), 1e-4));
    var out: Bounce;
    let pick = random();
    out.glossy = pick < chances.x + chances.y;
    if out.glossy {
        let varnish = vec2f(ggx_alpha(surface.coat_roughness));
        let alpha = select(brushed_alpha(surface), varnish, pick < chances.x);
        out.direction = reflect(-surface.view, axes * visible_normal(view, alpha, random2()));
        if dot(surface.normal, out.direction) <= 0.0 {
            return out;
        }
    } else {
        let is_through = surface.translucent > 0.0 && random() < surface.translucent;
        out.direction = cosine_direction(
            select(surface.normal, -surface.normal, is_through), random2());
    }
    let density = special_density(hit, out.direction);
    if density > 0.0 {
        out.density = density;
        out.weight = reflected(hit, out.direction) / density;
    }
    return out;
}

// Where light that comes out of skin or wax at `hit` went in. It is looked for straight above and below
// the places around, as in "BSSRDF Importance Sampling" (King et al., 2013). `weight` is how much of it
// gets through.
fn went_in(hit: Hit, weight: ptr<function, vec3f>) -> Hit {
    *weight = vec3f(1.0);
    let shape = scatter_shape(hit.surface.scatter, inner_color(hit.surface));
    let furthest = max(shape.r, max(shape.g, shape.b));
    // One of the colors says how far to look, and all of them how likely that was.
    let far = distance_of(shape[min(u32(random() * 3.0), 2u)], random() * 0.998);
    let most = distance_of(furthest, 0.999);
    let half = sqrt(max(most * most - far * far, 0.0)) + 1e-5;
    let axes = basis(hit.flat_normal);
    let angle = random() * 2.0 * PI;
    let start = hit.surface.position
        + (axes[0] * cos(angle) + axes[1] * sin(angle)) * far + hit.flat_normal * half;
    var found: Hit;
    if !trace(start, -hit.flat_normal, NOT_GLOWING, &found) || found.distance > 2.0 * half
        || found.inside || found.surface.scatter <= 0.0 {
        return hit;
    }
    let apart = distance(found.surface.position, hit.surface.position);
    // A steep surface is found less often.
    let turned = max(dot(found.flat_normal, hit.flat_normal), 0.2);
    *weight = min(profile(shape, apart) / (dot(profile(shape, far), vec3f(1.0 / 3.0)) * turned), vec3f(4.0));
    found.surface.view = found.surface.normal;
    found.distance = hit.distance;
    return found;
}

// How likely `hair_bounce` is to pick a direction: half of them anywhere, and the others where strands mirror
// light to, which is a band around them.
fn hair_density(hit: Hit, direction: vec3f) -> f32 {
    let surface = hit.surface;
    if hit.only_matte {
        return 1.0 / (4.0 * PI);
    }
    let sum = dot(surface.along, direction) + dot(surface.along, surface.view);
    let lobes = hair_lobes(surface, 0.0);
    let bands = hair_spread(sum, lobes[0]) + hair_spread(sum, lobes[1]) + hair_spread(sum, lobes[2]);
    return 0.5 / (4.0 * PI) + 0.5 * bands / 3.0 / (2.0 * PI);
}

fn hair_bounce(hit: Hit) -> Bounce {
    let surface = hit.surface;
    var out: Bounce;
    let pick = random();
    out.glossy = !hit.only_matte && pick < 0.5;
    var up = 1.0 - 2.0 * random();
    if out.glossy {
        let lobe = hair_lobes(surface, 0.0)[min(u32(pick * 6.0), 2u)];
        // From the normal distribution, after Box and Muller.
        let u = random2();
        let away = sqrt(-2.0 * log(1.0 - u.x)) * cos(2.0 * PI * u.y);
        up = lobe.x + lobe.y * away - dot(surface.along, surface.view);
        if abs(up) >= 1.0 {
            return out;
        }
    }
    let angle = random() * 2.0 * PI;
    let out_by = sqrt(max(1.0 - up * up, 0.0));
    out.direction = basis(surface.along) * vec3f(out_by * cos(angle), out_by * sin(angle), up);
    out.density = hair_density(hit, out.direction);
    out.weight = reflected(hit, out.direction) / out.density;
    return out;
}

// How likely `bounce` is to pick a direction.
fn bounce_density(hit: Hit, direction: vec3f) -> f32 {
    if HAS_HAIR && hit.surface.hair {
        return hair_density(hit, direction);
    }
    if HAS_TRAITS && hit.surface.special {
        return special_density(hit, direction);
    }
    return plain_density(hit, direction);
}

fn plain_density(hit: Hit, direction: vec3f) -> f32 {
    let surface = hit.surface;
    let chance = glossy_chance(hit);
    let n_l = dot(surface.normal, direction);
    if n_l <= 0.0 {
        return (1.0 - chance) * surface.translucent * -n_l / PI;
    }
    let alpha = ggx_alpha(surface.roughness);
    let n_v = max(dot(surface.normal, surface.view), 1e-4);
    let h = normalize(direction + surface.view);
    let a2 = alpha * alpha;
    let g1 = 2.0 / (n_v + sqrt(a2 + (1.0 - a2) * n_v * n_v));
    let glossy_density = g1 * ggx(saturate(dot(surface.normal, h)), alpha) / 4.0;
    return chance * glossy_density + (1.0 - chance) * (1.0 - surface.translucent) * n_l / PI;
}

// Picks where the light came from, either as if the surface were matte or as if it were glossy.
fn bounce(hit: Hit) -> Bounce {
    if HAS_HAIR && hit.surface.hair {
        return hair_bounce(hit);
    }
    if HAS_TRAITS && hit.surface.special {
        return special_bounce(hit);
    }
    let surface = hit.surface;
    let frame_of_surface = basis(surface.normal);
    let alpha = ggx_alpha(surface.roughness);
    let view = surface.view * frame_of_surface;
    let n_v = max(view.z, 1e-4);
    let chance = glossy_chance(hit);

    var out: Bounce;
    out.glossy = random() < chance;
    if out.glossy {
        let h = frame_of_surface * visible_normal(vec3f(view.xy, n_v), vec2f(alpha), random2());
        out.direction = reflect(-surface.view, h);
        if dot(surface.normal, out.direction) <= 0.0 {
            return out;
        }
    } else {
        let is_through = surface.translucent > 0.0 && random() < surface.translucent;
        let side = select(surface.normal, -surface.normal, is_through);
        out.direction = cosine_direction(side, random2());
    }
    let density = plain_density(hit, out.direction);
    if density > 0.0 {
        out.density = density;
        out.weight = reflected(hit, out.direction) / density;
    }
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

// How much of a way from the camera goes where it faces. All around the camera, all of it.
fn share_ahead(direction: vec3f) -> f32 {
    let ahead = -(frame.view * vec4f(direction, 0.0)).z;
    return max(ahead, frame.previous_jitter.w);
}

// How far away the see-through surface is that the camera sees first, or 0 if it sees none. For the
// denoiser it is a mirror that shows all the light of the path, so that the picture behind it, which
// the denoiser doesn't know, stays as it is.
var<private> seen_pane: f32 = 0.0;
// The light of fire and sparks right before the camera, and if a particle is the first thing that it sees. The
// denoiser doesn't get those: particle_veil.wgsl draws them on what it made.
var<private> veiled: vec3f = vec3f(0.0);
var<private> is_veiled: bool = false;
// The path still shows what the camera sees, straight or in mirrors, so that it finds the light of fire.
// Anything rougher gets that from the fire's lamp.
var<private> sees_fire: bool = true;

// What is between a surface and where it is seen from.
struct Seen {
    found: bool,
    // What light keeps on the way, and what is added to it.
    kept: vec3f,
    added: vec3f,
    distance: f32,
}

// Goes on through what is see-through, until something else is found. A see-through surface is found too,
// as often as it mirrors light or has a color of its own. `direction` is where the path goes in the end.
fn look(origin: vec3f, direction: ptr<function, vec3f>, mask: u32, no_mirrors: bool,
    hit: ptr<function, Hit>) -> Seen {
    var seen = Seen(false, vec3f(1.0), vec3f(0.0), 0.0);
    var start = origin;
    for (var i = 0u; i < MOST_PANES * 2u; i++) {
        let is_there = trace(start, *direction, mask, hit);
        if HAS_PARTICLES {
            let far = select(1.0e5, (*hit).distance, is_there);
            let from_camera = i == 0u && mask == EVERYTHING;
            let met = meet(start, *direction, far, sees_fire, from_camera);
            seen.added += seen.kept * met.glow;
            if from_camera {
                veiled = met.glow;
                is_veiled = met.found;
            }
            if met.found {
                *hit = particle_hit(met, start, *direction);
                seen.distance += met.distance;
                break;
            }
        }
        if !is_there {
            return seen;
        }
        seen.distance += (*hit).distance;
        if !HAS_GLASS || !(*hit).see_through {
            break;
        }
        let surface = (*hit).surface;
        if i == 0u && mask == EVERYTHING {
            seen_pane = seen.distance;
        }
        var mirrors = vec3f(0.0);
        if !(*hit).inside {
            seen.added += seen.kept * (*hit).glow * (*hit).opacity;
            mirrors = glass_mirrors(*hit);
            let own = (*hit).opacity;
            let most = max(mirrors.r, max(mirrors.g, mirrors.b));
            var mirror_chance = (1.0 - own) * clamp(most, 0.2, 0.9);
            if no_mirrors || most <= 0.0 {
                mirror_chance = 0.0;
            }
            let pick = random();
            // With light that is added, nothing is taken from what is behind.
            let own_chance = select(own, 0.5 * own, (*hit).adds);
            if pick < own_chance {
                seen.kept *= own / own_chance;
                (*hit).glow = vec3f(0.0);
                break;
            }
            if pick < own_chance + mirror_chance {
                seen.kept *= (1.0 - own) / mirror_chance;
                (*hit).only_glossy = true;
                (*hit).glow = vec3f(0.0);
                break;
            }
            seen.kept *= passes_glass(*hit) / (1.0 - own_chance - mirror_chance);
        }
        // Rough glass sends light a little to all sides.
        var normal = surface.normal;
        if (*hit).bends > 1.001 && surface.roughness > 0.05 {
            let axes = basis(normal);
            let view = vec3f((surface.view * axes).xy, max(dot(normal, surface.view), 1e-4));
            normal = axes * visible_normal(view, vec2f(ggx_alpha(surface.roughness)), random2());
        }
        var next = *direction;
        // A sheet without an inside doesn't bend what is behind it.
        if (*hit).is_solid {
            next = bent(*direction, normal, (*hit).bends, (*hit).inside);
            if all(next == vec3f(0.0)) {
                next = reflect(*direction, normal);
            }
        }
        *direction = next;
        start = leave(*hit, next);
        if i + 1u == MOST_PANES * 2u {
            seen.kept = vec3f(0.0);
        }
    }
    seen.found = true;
    (*hit).distance = seen.distance;
    return seen;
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

// What the methods in path_methods/ need to know of a path.
struct Step {
    position: vec3f,
    normal: vec3f,
    color: vec3f,
    // Rough enough to look alike from every side.
    is_rough: bool,
    // How much of its light gets to the camera, and all light before any reached it.
    carried: vec3f,
    light: vec3f,
}
var<private> steps: array<Step, max(KEPT, 1u)>;

// Bounced light on the surface that is seen.
struct Shared {
    light: vec3f,
    direction: vec3f,
}

// Where the first bounce led.
var<private> second_place: vec3f;
var<private> second_normal: vec3f;
var<private> second_is_sky: bool;
// The place of this path in the memory of a method.
var<private> grid_place: vec2u;

fn sky_is_picked() -> bool {
    return uses(USE_SKY) && frame.map.x > 0.0;
}

// How much light comes from a part of the HDRI, as `level` of its texture shows it.
fn sky_share(place: vec2u, level: u32) -> f32 {
    let height = f32(max(1024u >> level, 1u));
    let light = textureLoad(environment, place, level).rgb;
    return (light.r + light.g + light.b + 1e-4) * sin((f32(place.y) + 0.5) / height * PI);
}

// The levels of the HDRI, from two pixels to 512 x 256.
const SKY_FIRST = 10u;
const SKY_LAST = 2u;

// How likely `sunny_place` is to pick a direction.
fn sky_density(direction: vec3f) -> f32 {
    let around = atan2(direction.x, direction.z) - frame.map.y;
    let up = acos(clamp(direction.y, -1.0, 1.0));
    let uv = vec2f(fract(0.5 - around / (2.0 * PI)), up / PI);
    let last = min(vec2u(uv * vec2f(512.0, 256.0)), vec2u(511u, 255u));
    var chance = sky_share(vec2u(last.x >> 8u, 0u), SKY_FIRST);
    chance /= sky_share(vec2u(0u), SKY_FIRST) + sky_share(vec2u(1u, 0u), SKY_FIRST);
    for (var level = SKY_FIRST - 1u; level >= SKY_LAST; level--) {
        let place = last >> vec2u(level - SKY_LAST);
        let corner = place & vec2u(0xfffffffeu);
        var sum = 0.0;
        for (var i = 0u; i < 4u; i++) {
            sum += sky_share(corner + vec2u(i & 1u, i >> 1u), level);
        }
        chance *= sky_share(place, level) / sum;
    }
    return chance * 512.0 * 256.0 / (2.0 * PI * PI * max(sin(up), 1e-4));
}

// Picks a direction in the HDRI, more often where it is bright. The idea is from "Importance
// Sampling with Hierarchical Sample Warping" (Clarberg et al., 2005).
fn sunny_place() -> vec3f {
    let left = sky_share(vec2u(0u), SKY_FIRST);
    let right = sky_share(vec2u(1u, 0u), SKY_FIRST);
    var place = vec2u(u32(random() * (left + right) >= left), 0u);
    for (var level = SKY_FIRST - 1u; level >= SKY_LAST; level--) {
        let corner = place * 2u;
        var shares: vec4f;
        for (var i = 0u; i < 4u; i++) {
            shares[i] = sky_share(corner + vec2u(i & 1u, i >> 1u), level);
        }
        var rest = random() * (shares.x + shares.y + shares.z + shares.w);
        var quarter = 0u;
        for (; quarter < 3u; quarter++) {
            if rest < shares[quarter] {
                break;
            }
            rest -= shares[quarter];
        }
        place = corner + vec2u(quarter & 1u, quarter >> 1u);
    }
    let uv = (vec2f(place) + random2()) / vec2f(512.0, 256.0);
    let around = (0.5 - uv.x) * 2.0 * PI + frame.map.y;
    let up = uv.y * PI;
    return vec3f(sin(up) * sin(around), cos(up), sin(up) * cos(around));
}

// Light from the bright parts of an HDRI, which few bounces would find. It shares the work with
// those that do, as in "Optimally Combining Sampling Techniques for Monte Carlo Rendering" (Veach
// and Guibas, 1995).
fn skylight(hit: Hit) -> vec3f {
    let direction = sunny_place();
    found_direction = direction;
    let light = reflected(hit, direction) * panorama(direction, 0.0);
    if all(light == vec3f(0.0)) || !can_leave(hit, direction) {
        return vec3f(0.0);
    }
    found_way = direction;
    found_origin = leave(hit, direction);
    found_distance = 1.0e5;
    return light / (sky_density(direction) + bounce_density(hit, direction));
}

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
    // How likely the last bounce was.
    var density = 0.0;
    // How many surfaces the path reached.
    var count = 0u;
    // With a method that shares light, `light` starts again after the first surface.
    var direct = vec3f(0.0);
    var direct_matte = vec3f(0.0);
    var first_bounce: Bounce;
    var shared_open = 1.0;
    // The same surface as `first`, or where the light went into it.
    var first_hit: Hit;
    var first_carried = vec3f(1.0);
    var hit: Hit;
    for (var i = 0u; ; i++) {
        // Objects that glow by themselves are only seen by the camera. Their lamps are counted by
        // `lamplight`.
        let mask = select(NOT_GLOWING | GLASS, EVERYTHING, i == 0u);
        let way = look(origin, &direction, mask, diffuse > 0u && part.paths.caustics == 0u, &hit);
        if any(way.added > vec3f(0.0)) {
            let found = limited(carried * way.added, max(i, 1u) - 1u);
            light += found;
            matte += found * share;
        }
        carried *= way.kept;
        if !way.found {
            if i == 0u {
                let seen = background(direction) * carried + light;
                parts.color = saturate(seen);
                share_nothing();
                return seen;
            }
            if i == 1u {
                second_place = direction;
                second_is_sky = true;
            }
            if uses(USE_SKY) {
                var portion = 1.0;
                if sky_is_picked() {
                    portion = density / (density + sky_density(direction));
                }
                let found = limited(carried * sky(direction) * portion, i - 1u);
                light += found;
                matte += found * share;
            }
            break;
        }
        if i == 1u {
            second_place = hit.surface.position;
            second_normal = hit.flat_normal;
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
                share_nothing();
                return fog(light + carried * hit.surface.color * hit.emission, start_direction, hit.distance);
            }
            light += carried * hit.glow;
        }
        hit.only_matte = diffuse > 0u && part.paths.caustics == 0u;
        let blur = part.paths.filter_glossy;
        if blur > 0.0 && lowest_density < blur {
            let least = sqrt(1.0 - lowest_density / blur) * 0.5;
            hit.surface.roughness = max(hit.surface.roughness, sqrt(least));
            hit.surface.coat_roughness = max(hit.surface.coat_roughness, sqrt(least));
        }
        prepare(hit, i);
        let known = known_light(hit, i, lowest_density);
        if known.a > 0.0 {
            let found = limited(carried * known.rgb, i);
            light += found;
            matte += found * share;
            break;
        }
        if HAS_SCATTER && hit.surface.scatter > 0.0 {
            // Light is mirrored here, but the rest of it went in somewhere around.
            if !hit.only_matte && random() < 0.25 {
                hit.only_glossy = true;
                carried *= 4.0;
            } else {
                let factor = select(1.0 / 0.75, 1.0, hit.only_matte);
                var weight: vec3f;
                hit = went_in(hit, &weight);
                hit.only_matte = true;
                carried *= weight * factor;
            }
        }
        if HAS_HAIR && hit.surface.hair {
            // Paths find the light that shines through several strands by themselves. Without this it would
            // count twice, and fair hair would send on more light than it gets.
            let color = hit.surface.color;
            hit.surface.messy *= 1.0 - 0.75 * hit.surface.backlit * sqrt(saturate(max(color.r, max(color.g, color.b))));
        }
        // What the material itself says of how much light from all around gets here.
        let open = 1.0 - hit.surface.occluded;
        if i < KEPT {
            steps[i].position = hit.surface.position;
            steps[i].normal = hit.surface.normal;
            steps[i].color = hit.surface.color;
            steps[i].is_rough = hit.surface.roughness > 0.3 && !lets_through(hit.surface);
            steps[i].carried = carried;
            steps[i].light = light;
        }
        count++;
        // In a loop, because all of what one of them needs is in the shader only once then.
        for (var source = 0u; source < 3u; source++) {
            var found = vec3f(0.0);
            if source == 0u && uses(USE_SUN) {
                found = sunlight(hit);
            } else if source == 1u && uses(USE_LIGHTS) {
                found = lamplight(hit);
            } else if source == 2u && sky_is_picked() {
                found = skylight(hit) * open;
            }
            if is_dark(found) {
                continue;
            }
            found *= glass_between(found_origin, found_way, found_distance)
                * particles_between(found_origin, found_way, found_distance);
            found = limited(carried * found, i);
            light += found;
            if i == 0u && any(found > vec3f(0.0)) {
                share = matte_share(hit, found_direction);
            }
            matte += found * share;
        }
        var next = bounce(hit);
        next.weight *= open;
        density = next.density;
        if SHARES && i == 0u {
            shared_open = select(1.0, open, shares(hit));
            direct = light;
            direct_matte = matte;
            light = vec3f(0.0);
            first_hit = hit;
            first_carried = carried;
            if all(next.weight == vec3f(0.0)) || !can_leave(hit, next.direction) {
                break;
            }
            // The rest of the path starts again, without what the first surface does to it.
            carried = vec3f(1.0);
            first_bounce = next;
        } else {
            carried *= next.weight;
        }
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
        sees_fire = sees_fire && next.glossy && sharpest_roughness(hit.surface) < 0.2;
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
    learn(light, count);
    if SHARES {
        let found = shared_light(first_hit, first_bounce, light);
        let bounced = limited(found.light * shared_open * first_carried, 1u);
        light = direct + bounced;
        matte = direct_matte + bounced * matte_share(first_hit, found.direction);
    }
    parts.matte = matte / matte_color(first.surface);
    // Glow has no noise, and may have a sharp pattern, so the denoiser adds it by itself.
    parts.glossy = max(light - matte - first.glow - veiled, vec3f(0.0)) / glossy_color(first.surface);
    parts.distance = first.distance * share_ahead(start_direction);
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
    let direction = normalize(camera_direction(uv));
    grid_place = pixel / part.block;
    var sum = vec4f(follow(frame.camera_position.xyz, direction), 1.0);
    if seen_pane > 0.0 {
        seen_pane *= share_ahead(direction);
        // The denoiser adds the fog in front of it once more.
        let all = fog(vec3f(1.0), direction, seen_pane);
        let nothing = fog(vec3f(0.0), direction, seen_pane);
        parts.matte = vec3f(0.0);
        parts.glossy = max(sum.rgb - veiled - nothing, vec3f(0.0)) / max(all - nothing, vec3f(1e-3));
        parts.distance = seen_pane;
    }
    if is_veiled {
        parts.distance = 0.0;
    }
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
