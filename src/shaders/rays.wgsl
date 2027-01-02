// What rays hit, and the light there. For shaders that say `//#use rays`.

@group(0) @binding(1) var world: acceleration_structure;
@group(0) @binding(2) var<storage, read> objects: array<Object>;
@group(0) @binding(3) var<storage, read> materials: array<Material>;
@group(0) @binding(4) var<storage, read> meshes: array<vec4u>;
@group(0) @binding(5) var<storage, read> vertices: array<f32>;
@group(0) @binding(6) var<storage, read> indices: array<u32>;
@group(0) @binding(7) var<storage, read> lights: array<Light>;
// After the bindings of the shaders that use this.
@group(0) @binding(23) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(24) var colors: texture_2d_array<f32>;
@group(0) @binding(25) var values: texture_2d_array<f32>;
@group(0) @binding(26) var image_sampler: sampler;
@group(0) @binding(27) var<storage, read> parameters: array<vec4f>;

// Must match the masks in rays.rs.
const EVERYTHING = 0xffu;
const NOT_GLOWING = 1u;
const GLASS = 4u;
const ROOF = 8u;


struct Hit {
    surface: Surface,
    // The triangle's own direction, on the side the ray came from.
    flat_normal: vec3f,
    // From the flat triangle up to the round surface that its corners' normals describe.
    rise: vec3f,
    // The direction of that round surface, without bumps.
    round_normal: vec3f,
    distance: f32,
    emission: f32,
    // Light that it gives off, in addition to what it reflects.
    glow: vec3f,
    // The ray came from inside something solid.
    inside: bool,
    // Without its reflections, which would be caustics.
    only_matte: bool,
    // Without the rest, which went in somewhere else.
    only_glossy: bool,
    // What is behind it can be seen. Then these are as in `GraphResult`.
    see_through: bool,
    opacity: f32,
    bends: f32,
    passes: vec3f,
    adds: bool,
    // It has an inside.
    is_solid: bool,
}

fn load_vertex(index: u32, offset: u32) -> vec3f {
    let i = index * 6u + offset;
    return vec3f(vertices[i], vertices[i + 1u], vertices[i + 2u]);
}

// The places of a triangle's corners in `vertices` and `uvs`.
fn corners(mesh: vec4u, triangle: u32) -> vec3u {
    let first = mesh.x + triangle * 3u;
    return vec3u(indices[first], indices[first + 1u], indices[first + 2u]) + mesh.y;
}

// Many samples of the largest images look better than smaller ones, so nothing moves within a pixel.
fn graph_place(
    object: Object, front: f32, lies: mat2x3f, uv: vec2f, position: vec3f, normal: vec3f, view: vec3f,
) -> GraphPlace {
    var place: GraphPlace;
    place.lies = lies;
    place.uv = uv;
    place.position = position;
    place.normal = normal;
    place.view = view;
    place.time = frame.jitter.z;
    place.model = object.model;
    place.random = object.random;
    place.front = front;
    place.behind = FAR_BEHIND;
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
        let a = load_vertex(corner.x, 0u);
        let b = load_vertex(corner.y, 0u);
        let c = load_vertex(corner.z, 0u);
        let uv_a = image_place(object, uvs[corner.x], a, load_vertex(corner.x, 3u));
        let sides = Place(
            seen,
            image_place(object, uvs[corner.y], b, load_vertex(corner.y, 3u)) - uv_a,
            image_place(object, uvs[corner.z], c, load_vertex(corner.z, 3u)) - uv_a,
            transform_point(object.model, b) - transform_point(object.model, a),
            transform_point(object.model, c) - transform_point(object.model, a));
        // As in shadow.wgsl.
        let place = transform_point(object.model, position);
        let to_camera = normalize(frame.camera_position.xyz - place);
        let own = normalize(transform_normal(object.model, normal));
        let side = select(-1.0, 1.0, dot(own, to_camera) >= 0.0);
        return graph_is_solid(
            material.graph, material.parameters,
            graph_place(
                object, side, graph_lies(own * side, sides), seen, place, own * side, to_camera));
    }
    if image == 0u {
        return true;
    }
    var uv = uvs[corner.x] * w.x + uvs[corner.y] * w.y + uvs[corner.z] * w.z;
    if (object.tiled & IS_TILED) != 0u {
        let normal = load_vertex(corner.x, 3u) * w.x
            + load_vertex(corner.y, 3u) * w.y + load_vertex(corner.z, 3u) * w.z;
        let position = load_vertex(corner.x, 0u) * w.x
            + load_vertex(corner.y, 0u) * w.y + load_vertex(corner.z, 0u) * w.z;
        uv = image_place(object, uv, position, normal);
    }
    return textureSampleLevel(colors, image_sampler, uv, image - 1u, 0.0).a >= cutoff(material);
}

fn normal_of(object: Object, vertex: u32) -> vec3f {
    let normal = transform_normal(object.model, load_vertex(vertex, 3u));
    // Something pressed flat can have some without a length.
    return normal / max(length(normal), 1e-20);
}

// The way up from `position` to the plane that touches the round surface at `corner`, or nothing
// where the surface curves inwards. From Hanika, "Hacking the Shadow Terminator", 2021.
fn above_triangle(position: vec3f, corner: vec3f, normal: vec3f) -> vec3f {
    return max(dot(corner - position, normal), 0.0) * normal;
}

fn patch_direction(packed: vec2f) -> vec3f {
    let y = 1.0 - abs(packed.x) - abs(packed.y);
    let fold = max(-y, 0.0);
    return normalize(vec3f(
        packed.x - select(-fold, fold, packed.x >= 0.0), y,
        packed.y - select(-fold, fold, packed.y >= 0.0)));
}

// What stands in for leaves. See `patches` in voxels.rs.
fn hit_patch(
    object: Object, material: Material, number: u32, origin: vec3f, direction: vec3f, distance: f32,
    hit: ptr<function, Hit>,
) {
    let two = meshes[number / 2u];
    let look = select(two.xy, two.zw, number % 2u == 1u);
    let packed = unpack4x8snorm(look.y);
    let facing = normalize(transform_normal(object.model, patch_direction(packed.xy)));
    let side = select(1.0, -1.0, dot(facing, direction) > 0.0);
    // Images of colors are stored as screens show them.
    let c = unpack4x8unorm(look.x).rgb;
    let color = select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
    var made: Hit;
    made.flat_normal = facing * side;
    made.distance = distance;
    made.surface.position = origin + direction * distance;
    made.surface.normal = normalize(transform_normal(object.model, patch_direction(packed.zw))) * side;
    made.round_normal = made.surface.normal;
    made.surface.view = -direction;
    made.surface.color = color * material.color;
    made.surface.roughness = material.roughness;
    made.surface.metallic = material.metallic;
    made.surface.translucent = translucency(material);
    made.surface.dull = material.dull;
    made.surface.scatter = material.scatter;
    *hit = made;
}

fn trace(origin: vec3f, direction: vec3f, mask: u32, hit: ptr<function, Hit>) -> bool {
    let is_there = trace_dry(origin, direction, mask, hit);
    //#weather if is_there && (*hit).emission <= 0.0 && !(*hit).see_through {
    //#weather     rain_on(hit);
    //#weather }
    return is_there;
}

// What rain and snow left on it, if nothing is above it.
//#weather var<private> hit_moves: bool;
//#weather fn rain_on(hit: ptr<function, Hit>) {
//#weather     if max(frame.weather.x, frame.weather.y) <= 0.0 || (*hit).surface.normal.y < -0.35 {
//#weather         return;
//#weather     }
//#weather     let start = (*hit).surface.position + (*hit).flat_normal * 0.01 + vec3f(0.0, 0.12, 0.0);
//#weather     var query: ray_query;
//#weather     let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_CULL_NO_OPAQUE;
//#weather     rayQueryInitialize(&query, world,
//#weather         RayDesc(flags, ROOF, 0.0, 5000.0, start, vec3f(0.0, 1.0, 0.0)));
//#weather     while rayQueryProceed(&query) {}
//#weather     if rayQueryGetCommittedIntersection(&query).kind != RAY_QUERY_INTERSECTION_NONE {
//#weather         return;
//#weather     }
//#weather     let surface = (*hit).surface;
//#weather     let made = weathered(surface.position, surface.normal, surface.color, surface.roughness, surface.metallic,
//#weather         1.0, hit_moves);
//#weather     (*hit).surface.normal = made.normal;
//#weather     (*hit).surface.color = made.color;
//#weather     (*hit).surface.roughness = made.roughness;
//#weather     (*hit).surface.metallic = made.metallic;
//#weather     // Snow lies on the varnish too.
//#weather     (*hit).surface.coat *= 1.0 - made.snow;
//#weather     (*hit).surface.fuzz *= 1.0 - made.snow;
//#weather }

fn trace_dry(origin: vec3f, direction: vec3f, mask: u32, hit: ptr<function, Hit>) -> bool {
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
    //#weather hit_moves = (object.tiled & MOVES) != 0u;
    let material = materials[object.material];
    // x: the first index, y: the first vertex, z: 1 if it is seen from both sides,
    // w: its first patch, or 0 if it has none
    let mesh = meshes[object.mesh];
    if HAS_PATCHES && mesh.w != 0u {
        hit_patch(object, material, mesh.w + found.primitive_index, origin, direction, found.t, hit);
        return true;
    }
    let corner = corners(mesh, found.primitive_index);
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
    (*hit).inside = side < 0.0 && mesh.z == 0u;
    (*hit).is_solid = mesh.z == 0u;
    (*hit).surface.position = pa * (1.0 - w.x - w.y) + pb * w.x + pc * w.y;
    (*hit).surface.normal = normalize(transform_normal(object.model, normal)) * side;
    (*hit).round_normal = (*hit).surface.normal;
    (*hit).rise = vec3f(0.0);
    // Leaves and blades are flat, and their normals may be those of the whole plant.
    if mesh.z == 0u {
        let position = (*hit).surface.position;
        let up = (*hit).flat_normal;
        let na = normal_of(object, a) * side;
        let nb = normal_of(object, b) * side;
        let nc = normal_of(object, c) * side;
        // A box with the normals of a ball is still a box.
        let round = smoothstep(0.7, 0.85, min(dot(na, up), min(dot(nb, up), dot(nc, up))));
        (*hit).rise = round * (above_triangle(position, pa, na) * (1.0 - w.x - w.y)
            + above_triangle(position, pb, nb) * w.x + above_triangle(position, pc, nc) * w.y);
    }
    (*hit).surface.view = -direction;
    //#tracks var pressed = Pressed(vec3f(0.0), (*hit).surface.normal, 0.0);
    //#tracks if object.clear > 0.0 {
    //#tracks     pressed = pressed_ground((*hit).surface.position, (*hit).surface.normal, -direction, object.clear);
    //#tracks     (*hit).surface.normal = pressed.normal;
    //#tracks }
    (*hit).surface.color = material.color;
    (*hit).surface.roughness = material.roughness;
    (*hit).surface.metallic = material.metallic;
    (*hit).surface.translucent = translucency(material);
    (*hit).surface.dull = material.dull;
    (*hit).surface.scatter = material.scatter;
    (*hit).surface.special = false;
    (*hit).surface.shiny = 0.0;
    (*hit).surface.occluded = 0.0;
    (*hit).surface.coat = 0.0;
    (*hit).surface.stretch = 0.0;
    (*hit).surface.fuzz = 0.0;
    (*hit).surface.hair = false;
    (*hit).glow = vec3f(0.0);
    (*hit).only_glossy = false;
    (*hit).see_through = object.batch == SEE_THROUGH;
    if material.graph != 0u || any(material.images != vec2u(0u)) {
        let uv_a = image_place(object, uvs[a], load_vertex(a, 0u), load_vertex(a, 3u));
        let uv_x = image_place(object, uvs[b], load_vertex(b, 0u), load_vertex(b, 3u)) - uv_a;
        let uv_y = image_place(object, uvs[c], load_vertex(c, 0u), load_vertex(c, 3u)) - uv_a;
        var place = Place(uv_a + uv_x * w.x + uv_y * w.y, uv_x, uv_y, pb - pa, pc - pa);
        //#tracks place.uv += moved_on_images(place, pressed.moved);
        if material.graph != 0u {
            let normal = (*hit).surface.normal;
            var seen = (*hit).surface.position;
            //#tracks seen += pressed.moved;
            let made = run_graph(
                material.graph, material.parameters,
                graph_place(
                    object, side, graph_lies(normal, place), place.uv, seen,
                    normal, -direction));
            (*hit).surface = graph_surface((*hit).surface, made, place);
            //#tracks (*hit).surface.color = pressed_color((*hit).surface.color, pressed.depth);
            (*hit).emission = select(0.0, 1.0, made.is_flat);
            (*hit).glow = max(made.glow, vec3f(0.0));
            // Like a sheet, both sides of it are outside.
            (*hit).inside = (*hit).inside && !made.two_sided;
            (*hit).is_solid = (*hit).is_solid && !made.two_sided;
            (*hit).opacity = saturate(made.opacity);
            (*hit).bends = clamp(made.bends, 1.0, 4.0);
            (*hit).passes = saturate(made.passes);
            (*hit).adds = made.adds;
            return true;
        }
        // Many samples of the largest images look better than smaller ones.
        (*hit).surface = add_images((*hit).surface, material, place, mat2x2f());
    }
    //#tracks (*hit).surface.color = pressed_color((*hit).surface.color, pressed.depth);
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

// How much of what is mirrored at a right angle, and at others, a see-through surface mirrors.
fn glass_mirrors(hit: Hit) -> vec3f {
    let surface = hit.surface;
    if hit.emission > 0.0 {
        return vec3f(0.0);
    }
    let n_v = saturate(dot(surface.normal, surface.view));
    return max(fresnel(surface, n_v), vec3f(coat_fresnel(surface, n_v)));
}

// What light keeps that goes straight through it.
fn passes_glass(hit: Hit) -> vec3f {
    if hit.adds || hit.inside {
        return vec3f(1.0);
    }
    return (1.0 - hit.opacity) * (1.0 - glass_mirrors(hit)) * hit.passes;
}

// Only what follows light to the end asks for what see-through things take from it. Everything else
// takes them for air.
const MOST_PANES = 16u;

fn glass_between(origin: vec3f, direction: vec3f, distance: f32) -> vec3f {
    var kept = vec3f(1.0);
    if !HAS_GLASS {
        return kept;
    }
    var start = origin;
    var left = distance;
    for (var i = 0u; i < MOST_PANES; i++) {
        var hit: Hit;
        if !trace(start, direction, GLASS, &hit) || hit.distance >= left {
            break;
        }
        kept *= passes_glass(hit);
        start = leave(hit, direction);
        left -= hit.distance;
    }
    return kept;
}

// If light can leave a surface in a direction. Only thin things let it through.
fn can_leave(hit: Hit, direction: vec3f) -> bool {
    return lets_through(hit.surface) || dot(hit.flat_normal, direction) > 0.0;
}

// Just off the surface, on the side of `direction`, so that a ray doesn't hit where it starts.
fn leave(hit: Hit, direction: vec3f) -> vec3f {
    let p = abs(hit.surface.position);
    let side = select(-1.0, 1.0, dot(hit.flat_normal, direction) > 0.0);
    return hit.surface.position + hit.flat_normal * side * (2e-4 + 2e-6 * max(p.x, max(p.y, p.z)));
}

// How far above the triangle a ray to the sun or a lamp starts, where flat triangles would put
// their own edges into low light. Higher light needs less, and then the shadows of what stands
// close to the surface stay whole. `away` is how far the light is.
fn rise_to(hit: Hit, direction: vec3f, away: f32) -> vec3f {
    let height = dot(hit.round_normal, direction);
    if height <= 0.0 || all(hit.rise == vec3f(0.0)) {
        return vec3f(0.0);
    }
    let low = 1.0 - smoothstep(0.1, 0.4, dot(hit.flat_normal, direction));
    // Never past a lamp.
    return hit.rise * low * min(0.5 * height * away / length(hit.rise), 1.0);
}

fn can_see(hit: Hit, direction: vec3f, rise: vec3f) -> bool {
    return can_leave(hit, direction) || any(rise != vec3f(0.0));
}

fn leave_round(hit: Hit, direction: vec3f, rise: vec3f) -> vec3f {
    if all(rise == vec3f(0.0)) {
        return leave(hit, direction);
    }
    return leave(hit, hit.flat_normal) + rise;
}

// How much light from `light` goes on to where the ray came from, including the cosine. Shaders become
// much larger with everything that asks for it again, so this asks only once.
fn reflected(hit: Hit, light: vec3f) -> vec3f {
    let sent = sent_on(hit.surface, light);
    return select(sent.matte, vec3f(0.0), hit.only_glossy) + select(sent.glossy, vec3f(0.0), hit.only_matte);
}

// How much of the light from `light` that a surface sends on is matte, not glossy.
fn matte_share(hit: Hit, light: vec3f) -> vec3f {
    if hit.only_matte || hit.only_glossy {
        return vec3f(f32(hit.only_matte));
    }
    let sent = sent_on(hit.surface, light);
    return saturate(sent.matte / max(sent.matte + sent.glossy, vec3f(1e-9)));
}

// Where the light came from that `sunlight`, `lamplight` or `skylight` found last, and its way. They don't
// look if something is in it: see `is_dark` and `glass_between`. Each ray makes a shader much larger, and
// Windows' software graphics card gives up on one that is too large.
var<private> found_direction: vec3f;
var<private> found_origin: vec3f;
var<private> found_way: vec3f;
var<private> found_distance: f32;

// True if there was no light, or something solid is in its way.
fn is_dark(found: vec3f) -> bool {
    return all(found == vec3f(0.0)) || blocked(found_origin, found_way, found_distance);
}

fn sunlight(hit: Hit) -> vec3f {
    // Anywhere on the sun's disc.
    let u = random2();
    let radius = sqrt(u.x) * frame.sun_direction.w;
    let around = vec2f(cos(u.y * 2.0 * PI), sin(u.y * 2.0 * PI)) * radius;
    let direction = normalize(basis(frame.sun_direction.xyz) * vec3f(around, 1.0));
    found_direction = direction;
    let light = reflected(hit, direction) * frame.sun_color.rgb;
    let rise = rise_to(hit, direction, 1.0e5);
    if all(light == vec3f(0.0)) || !can_see(hit, direction, rise) {
        return vec3f(0.0);
    }
    found_way = direction;
    found_origin = leave_round(hit, direction, rise);
    found_distance = 1.0e5;
    return light;
}

// Picks one lamp, more often if it would add more light.
fn lamplight(hit: Hit) -> vec3f {
    var sum = 0.0;
    var chosen = vec3f(0.0);
    var chosen_weight = 0.0;
    var chosen_position = vec3f(0.0);
    let u = random2();
    for (var i = 0u; i < frame.light_count; i++) {
        let to_light = lights[i].position - hit.surface.position;
        let distance = length(to_light);
        if distance >= lights[i].range {
            continue;
        }
        let place = place_on_lamp(lights[i], hit.surface.position, u);
        let light = reflected(hit, normalize(place - hit.surface.position))
            * light_from(lights[i], hit.surface.position, place);
        let weight = light.r + light.g + light.b;
        sum += weight;
        if weight > 0.0 && random() * sum < weight {
            chosen = light;
            chosen_weight = weight;
            chosen_position = place;
        }
    }
    if chosen_weight == 0.0 {
        return vec3f(0.0);
    }
    found_direction = normalize(chosen_position - hit.surface.position);
    let rise = rise_to(hit, found_direction, distance(chosen_position, hit.surface.position));
    let origin = leave_round(hit, found_direction, rise);
    let to_light = chosen_position - origin;
    let away = length(to_light);
    if !can_see(hit, found_direction, rise) {
        return vec3f(0.0);
    }
    found_way = to_light / away;
    found_origin = origin;
    found_distance = away;
    return chosen * sum / chosen_weight;
}
