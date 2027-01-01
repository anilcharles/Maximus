//#use clouds
//#use probes
// Draws one see-through object after another on the lit picture: what is behind it, bent and colored,
// what it mirrors, and its own light. The path tracer does the same in `look`.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var<storage, read> parameters: array<vec4f>;
@group(0) @binding(4) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(5) var colors: texture_2d_array<f32>;
@group(0) @binding(6) var values: texture_2d_array<f32>;
@group(0) @binding(7) var image_sampler: sampler;
// The picture and its depths without what is being drawn, because what is drawn on can't be read.
@group(0) @binding(8) var below: texture_2d<f32>;
@group(0) @binding(9) var depth_below: texture_depth_2d;
@group(0) @binding(10) var linear_sampler: sampler;
@group(0) @binding(11) var<uniform> views: array<View, VIEWS>;
@group(0) @binding(12) var shadow_map: texture_depth_2d_array;
// 13 to 16 are the probes.
@group(0) @binding(17) var shadow_sampler: sampler_comparison;
@group(0) @binding(18) var<storage, read> lights: array<Light>;
@group(0) @binding(19) var reflection_table: texture_2d<f32>;
@group(0) @binding(22) var<storage, read> clusters: array<u32>;
@group(0) @binding(23) var<storage, read> boxes: array<MeshBox>;
// All vertices, with 6 numbers each, to find out where they were.
@group(0) @binding(26) var<storage, read> vertices: array<f32>;
// How air.wgsl added up the fog.
@group(0) @binding(27) var fog_cells: texture_3d<f32>;

// The box around a mesh. Must match `MeshBox` in glass.rs.
struct MeshBox {
    center: vec3f,
    // From the center to the sides. All 0 if the mesh has no inside.
    sides: vec3f,
}

const STEPS = 40u;
// How many rays rough glass follows, and in how many places around each it looks.
const ROUGH_RAYS = 6u;
const ROUGH_PLACES = 4u;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) normal: vec3f,
    @location(1) @interpolate(flat) object: u32,
    @location(2) now: vec3f,
    @location(3) before: vec3f,
    @location(4) uv: vec2f,
    @location(5) position: vec3f,
    // Before the object's own transform.
    @location(6) own_position: vec3f,
}

// As in gbuffer.wgsl.
fn position_before(object: Object, vertex: u32, position: vec3f) -> vec3f {
    if object.before == 0u {
        return position;
    }
    let at = (vertex + object.before) * 6u;
    return vec3f(vertices[at], vertices[at + 1u], vertices[at + 2u]);
}

@vertex
fn vs_main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    let object = objects[instance];
    let still = transform_point(object.model, position);
    let world = swayed(object, object.model, still, frame.jitter.z);
    let clip = frame.view_projection * vec4f(world, 1.0);
    let previous_still = transform_point(
        object.previous_model, position_before(object, vertex, position));
    let previous = swayed(object, object.previous_model, previous_still, frame.wind.z);
    var out: VertexOutput;
    out.clip_position = clip;
    out.normal = transform_normal(object.model, normal);
    out.object = instance;
    out.now = clip.xyw;
    out.before = (frame.previous_view_projection * vec4f(previous, 1.0)).xyw;
    out.uv = image_place(object, uvs[vertex], position, normal);
    out.position = world;
    out.own_position = position;
    return out;
}

struct FragmentOutput {
    @location(0) light: vec4f,
    @location(1) motion: vec2f,
}

// What the path tracer's denoiser knows of it. See `seen_pane` in path_trace.wgsl.
struct SurfaceOutput {
    @location(0) color: vec4f,
    @location(1) normal: vec4f,
    @location(2) motion: vec2f,
    //#glow @location(3) glow: vec4f,
    //#traits @location(4) traits: vec2u,
}

// As a mirror, because what is seen in it has to stay sharp too.
@fragment
fn fs_surface(in: VertexOutput, @builtin(front_facing) front: bool) -> SurfaceOutput {
    var out: SurfaceOutput;
    let normal = normalize(in.normal) * select(-1.0, 1.0, front);
    out.color = vec4f(1.0);
    out.normal = vec4f(encode_direction(normal), 0.03, 0.0);
    //#glow out.glow = vec4f(0.0);
    //#traits out.traits = vec2u(0u);
    out.motion = motion_of(in);
    return out;
}

fn motion_of(in: VertexOutput) -> vec2f {
    let now = in.now.xy / in.now.z - frame.jitter.xy;
    return (now - in.before.xy / in.before.z) * vec2f(0.5, -0.5);
}

fn sun_reaches(position: vec3f) -> f32 {
    if !uses(USE_SHADOWS) {
        return 1.0;
    }
    for (var i = 0u; i < CASCADES; i++) {
        let clip = (views[i + 1u].view_projection * vec4f(position, 1.0)).xyz;
        let place = clip.xy * vec2f(0.5, -0.5) + 0.5;
        if all(place > vec2f(0.004)) && all(place < vec2f(0.996)) && clip.z < 1.0 {
            return textureSampleCompareLevel(shadow_map, shadow_sampler, place, i, clip.z + 0.0005);
        }
    }
    return 1.0;
}

// Must match `NEAREST` and `FARTHEST` in air.wgsl.
const FOG_NEAREST = 0.5;
const FOG_FARTHEST = 400.0;

// As in particles.wgsl: the light of the fog before something, and how much shines through that. None with
// `volumetrics` for what is behind water, because air.wgsl adds it later.
fn fog_before(uv: vec2f, direction: vec3f, distance: f32) -> vec4f {
    if !uses(USE_VOLUMETRICS) {
        let light = fog(vec3f(0.0), direction, distance);
        return vec4f(light, saturate(fog(vec3f(1.0), direction, distance).g - light.g));
    }
    let deep = f32(textureDimensions(fog_cells).z);
    if deep < 2.0 {
        return NO_FOG;
    }
    let slice = log(max(distance, FOG_NEAREST) / FOG_NEAREST) / log(FOG_FARTHEST / FOG_NEAREST);
    let place = clamp(slice, 0.0, 1.0) - 0.5 / deep;
    let near = textureSampleLevel(
        fog_cells, linear_sampler, vec3f(uv, max(place, 0.5 / deep)), 0.0);
    if distance <= FOG_FARTHEST {
        return near;
    }
    // As in air.wgsl, what is further away than the cells fades into the sky.
    let start = frame.camera_position.y + direction.y * FOG_FARTHEST;
    let end = frame.camera_position.y + direction.y * distance;
    let visible = exp(-fog_depth(start, end, distance - FOG_FARTHEST));
    return vec4f(near.rgb + near.a * (1.0 - visible) * background(direction), near.a * visible);
}

// Further than anything where there is only sky.
fn distance_below(uv: vec2f) -> f32 {
    let size = vec2f(textureDimensions(depth_below));
    let pixel = vec2u(clamp(uv * size, vec2f(0.0), size - 1.0));
    return view_distance(textureLoad(depth_below, pixel, 0));
}

// xy: the place in the picture, z: how far away
fn on_picture(position: vec3f) -> vec3f {
    let clip = frame.view_projection * vec4f(position, 1.0);
    return vec3f(clip.xy / clip.w * vec2f(0.5, -0.5) + 0.5, clip.w);
}

fn is_inside(uv: vec2f) -> bool {
    return all(uv > vec2f(0.0)) && all(uv < vec2f(1.0));
}

// Less near the edges, so that what is known doesn't end suddenly there.
fn known_at(uv: vec2f) -> f32 {
    return saturate(min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y)) * 12.0);
}

// Where a ray meets something in the picture.
struct Met {
    uv: vec2f,
    distance: f32,
    // How much of it is known.
    known: f32,
}

fn meet(position: vec3f, direction: vec3f) -> Met {
    var before = 0.0;
    var next = 0.05;
    var was_in_front = true;
    for (var i = 0u; i < STEPS; i++) {
        let place = on_picture(position + direction * next);
        if place.z <= frame.slopes.z || !is_inside(place.xy) {
            return Met();
        }
        let is_in_front = place.z <= distance_below(place.xy);
        if was_in_front && !is_in_front {
            // Closer to where it got behind something.
            var near = before;
            var far = next;
            for (var turn = 0u; turn < 9u; turn++) {
                let middle = (near + far) * 0.5;
                let there = on_picture(position + direction * middle);
                if there.z > distance_below(there.xy) {
                    far = middle;
                } else {
                    near = middle;
                }
            }
            let hit = on_picture(position + direction * far);
            // Or it only went on behind the edge of something nearer.
            if hit.z - distance_below(hit.xy) < 0.05 + 0.02 * hit.z {
                return Met(hit.xy, far, known_at(hit.xy));
            }
        }
        was_in_front = is_in_front;
        before = next;
        next *= 1.25;
    }
    return Met();
}

// How far `meet` looks at least.
const NEAR_ENOUGH = 250.0;

// Or what is further away, such as mountains and the sky, if the ray goes there.
fn meet_or_sky(position: vec3f, direction: vec3f) -> Met {
    let met = meet(position, direction);
    if met.known > 0.0 {
        return met;
    }
    let end = on_picture(position + direction * 1000.0);
    if end.z > 0.0 && is_inside(end.xy) {
        let there = distance_below(end.xy);
        if there > NEAR_ENOUGH + on_picture(position).z {
            return Met(end.xy, min(there, 1000.0), known_at(end.xy));
        }
    }
    return Met();
}

// If the picture shows something there that can be behind what is `distance` away.
fn is_behind(uv: vec2f, distance: f32) -> bool {
    let there = distance_below(uv);
    // Previews have no sky, but glass should look like glass in them.
    return there >= distance && (frame.jitter.w == 0.0 || there < 5000.0);
}

// What is seen through rough glass: the average of a few rays, and of a few places around each of them.
// `far` is what comes from there otherwise.
fn spread_out(way: Way, spread: f32, far: vec3f, distance: f32, shift: f32) -> vec3f {
    let axes = basis(way.direction);
    var sum = vec3f(0.0);
    var count = 0.0;
    for (var ray = 0u; ray < ROUGH_RAYS; ray++) {
        let aside = disc(ray, ROUGH_RAYS, shift) * spread;
        let direction = normalize(axes * vec3f(aside, 1.0));
        let met = meet_or_sky(way.start, direction);
        if met.known <= 0.0 {
            sum += far * f32(ROUGH_PLACES);
            count += f32(ROUGH_PLACES);
            continue;
        }
        let wide = 0.5 * spread * met.distance / min(max(distance_below(met.uv), 0.01), 1000.0);
        for (var i = 0u; i < ROUGH_PLACES; i++) {
            let at = met.uv + disc(i, ROUGH_PLACES, fract(shift + f32(ray) * 0.618)) * wide
                / (2.0 * frame.slopes.xy);
            if is_inside(at) && is_behind(at, distance) {
                let found = textureSampleLevel(below, linear_sampler, at, 0.0).rgb;
                sum += mix(far, found, met.known);
                count += 1.0;
            }
        }
    }
    return select(far, sum / max(count, 1.0), count > 0.0);
}

// One of `count` places around the middle, more of them near it, as rough glass spreads light.
fn disc(index: u32, count: u32, shift: f32) -> vec2f {
    let part = (f32(index) + 0.5) / f32(count) * 0.92;
    let angle = f32(index) * 2.399963 + shift * 2.0 * PI;
    return vec2f(cos(angle), sin(angle)) * sqrt(part / (1.0 - part));
}

const NO_FOG = vec4f(0.0, 0.0, 0.0, 1.0);

// What comes from a direction, if it isn't in the picture. `air` is the fog before the sky.
fn from_afar(position: vec3f, normal: vec3f, view: vec3f, direction: vec3f, roughness: f32,
    air: vec4f) -> vec3f {
    var found = vec3f(0.0);
    if uses(USE_SKY) {
        found = sky_reflection(direction, roughness) * air.a + air.rgb;
    }
    if uses(USE_GI) && frame.probe_levels[0].w > 0.0 {
        let around = probe_light_at(position, normal, view, direction);
        if around.ready {
            // As in lighting.wgsl.
            let open = dot(around.mirrored, vec3f(1.0))
                / max(dot(sky_irradiance(direction), vec3f(1.0)), 1e-4);
            let clear = select(0.0, saturate(2.0 * open - 1.0), uses(USE_SKY));
            found = mix(around.mirrored / PI, found, clear);
        }
    }
    return found;
}

// How light leaves an object.
struct Way {
    start: vec3f,
    direction: vec3f,
}

fn way_through(in: VertexOutput, object: Object, normal: vec3f, direction: vec3f, bends: f32,
    two_sided: bool) -> Way {
    let inside = bent(direction, normal, bends, false);
    let around = boxes[object.mesh];
    let x = object.model[0].xyz;
    let y = object.model[1].xyz;
    let z = object.model[2].xyz;
    let volume = dot(x, cross(y, z));
    if two_sided || all(around.sides == vec3f(0.0)) || abs(volume) < 1e-20 {
        return Way(in.position, direction);
    }
    // Until the other side of the box.
    let own = (cross(y, z) * inside.x + cross(z, x) * inside.y + cross(x, y) * inside.z) / volume;
    let ends = select(vec3f(-1.0), vec3f(1.0), own >= vec3f(0.0));
    let far = (ends * around.sides - (in.own_position - around.center))
        / select(own, vec3f(1e-9), abs(own) < vec3f(1e-9));
    let box_exit = max(min(far.x, min(far.y, far.z)), 0.0);
    // Until the other side of a ball, if that is nearer.
    let sizes = vec3f(length(vec3f(x.x, y.x, z.x)), length(vec3f(x.y, y.y, z.y)),
        length(vec3f(x.z, y.z, z.z))) * around.sides;
    let ball_exit = 2.0 * max(sizes.x, max(sizes.y, sizes.z)) * saturate(-dot(normal, inside));
    if box_exit <= ball_exit {
        var side = vec3f(0.0);
        if far.x <= min(far.y, far.z) {
            side.x = ends.x;
        } else if far.y <= far.z {
            side.y = ends.y;
        } else {
            side.z = ends.z;
        }
        let out = normalize(transform_normal(object.model, side)) * sign(volume);
        var next = bent(inside, -out, bends, true);
        if all(next == vec3f(0.0)) {
            next = reflect(inside, -out);
        }
        return Way(in.position + inside * box_exit, next);
    }
    let out = reflect(normal, inside);
    var next = bent(inside, -out, bends, true);
    if all(next == vec3f(0.0)) {
        next = reflect(inside, -out);
    }
    return Way(in.position + inside * ball_exit, next);
}

fn lamps_on(surface: Surface, uv: vec2f, opacity: f32) -> vec3f {
    var sum = vec3f(0.0);
    if !uses(USE_LIGHTS) {
        return sum;
    }
    if !uses(USE_CLUSTERS) {
        for (var i = 0u; i < frame.light_count; i++) {
            sum += lamp_on(surface, i, opacity);
        }
        return sum;
    }
    let distance = on_picture(surface.position).z;
    let tile = min(vec2u(uv * vec2f(CLUSTERS.xy)), CLUSTERS.xy - 1u);
    let cluster = (cluster_slice(distance) * CLUSTERS.y + tile.y) * CLUSTERS.x + tile.x;
    let words = cluster_words();
    for (var word = 0u; word < words; word++) {
        var bits = clusters[cluster * words + word];
        while bits != 0u {
            let bit = firstTrailingBit(bits);
            bits &= bits - 1u;
            sum += lamp_on(surface, word * 32u + bit, opacity);
        }
    }
    return sum;
}

fn lamp_on(surface: Surface, index: u32, opacity: f32) -> vec3f {
    let light = lights[index];
    let to_light = light.position - surface.position;
    let distance = length(to_light);
    if distance >= light.range {
        return vec3f(0.0);
    }
    return sends(facing_lamp(surface, light, distance), to_light / distance, opacity) * light.color
        * falloff(distance, light.range);
}

// What it mirrors, and as much of its own color as there is of it.
fn sends(surface: Surface, to_light: vec3f, opacity: f32) -> vec3f {
    let sent = sent_on(surface, to_light);
    return sent.matte * opacity + sent.glossy;
}

@fragment
fn fs_main(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    let place = Place(in.uv, dpdx(in.uv), dpdy(in.uv), dpdx(in.position), dpdy(in.position));
    let object = objects[in.object];
    let material = materials[object.material];
    let uv = in.clip_position.xy * frame.size.zw;
    let from_camera = in.position - frame.camera_position.xyz;
    let distance = length(from_camera);
    let direction = from_camera / distance;

    var surface: Surface;
    surface.position = in.position;
    surface.view = -direction;
    surface.normal = normalize(in.normal) * select(-1.0, 1.0, front);
    surface.translucent = translucency(material);
    let flat = surface.normal;
    let made = run_graph(material.graph, material.parameters, GraphPlace(
        place.uv, place.uv_x, place.uv_y, place.x, place.y, in.position, flat, -direction,
        frame.jitter.z, graph_lies(flat, place), object.model, object.random,
        select(-1.0, 1.0, front), distance_below(uv),
        textureSampleLevel(below, linear_sampler, uv, 0.0).rgb));
    surface = graph_surface(surface, made, place);
    if material.graph == 0u {
        // Never happens, but shaders have to use everything that is bound to them.
        surface = add_images(surface, material, place, mat2x2f(place.uv_x, place.uv_y));
    }
    // Nothing bends around its edge.
    surface.normal = normalize(surface.normal
        + surface.view * max(0.0, 0.01 - dot(surface.normal, surface.view)));
    let opacity = saturate(made.opacity);
    let bends = clamp(made.bends, 1.0, 4.0);
    let n_v = saturate(dot(surface.normal, surface.view));
    let shift = fract(52.9829189
        * fract(dot(floor(in.clip_position.xy), vec2f(0.06711056, 0.00583715)))
        + select(0.0, f32(frame.number % 16u) * 0.618, uses(USE_UPSCALING)));

    // What is behind it. As in air.wgsl, the sky is twice as far away as the cells.
    var sky_air = NO_FOG;
    if uses(USE_VOLUMETRICS) && frame.jitter.w == 0.0 {
        sky_air = fog_before(uv, direction, 2.0 * FOG_FARTHEST);
    }
    var behind = textureSampleLevel(below, linear_sampler, uv, 0.0).rgb;
    if bends > 1.001 && !made.adds {
        let way = way_through(in, object, surface.normal, direction, bends, made.two_sided);
        var there = Met(uv, max(distance_below(uv) - in.now.z, 0.0), 1.0);
        if dot(way.direction, direction) > 0.9999 {
            // Only moved to the side.
            let seen = on_picture(way.start + way.direction * min(there.distance, 1000.0));
            if is_inside(seen.xy) {
                there.uv = seen.xy;
            }
        } else {
            there = meet_or_sky(way.start, way.direction);
        }
        if !is_behind(there.uv, in.now.z) {
            there.known = 0.0;
        }
        // Rough glass spreads it.
        let spread = ggx_alpha(surface.roughness) * (bends - 1.0) * 1.5;
        let is_rough = surface.roughness > 0.05 && spread * there.distance
            > frame.slopes.y * frame.size.w * min(distance_below(there.uv), 1000.0);
        var far = vec3f(0.0);
        if there.known < 1.0 || is_rough {
            far = from_afar(in.position, -flat, direction, way.direction,
                surface.roughness * saturate((bends - 1.0) * 2.0), sky_air);
        }
        if is_rough {
            behind = spread_out(way, spread, far, in.now.z, shift);
        } else {
            let found = textureSampleLevel(below, linear_sampler, there.uv, 0.0).rgb;
            behind = mix(far, found, there.known);
        }
    } else if !is_behind(uv, in.now.z) {
        behind = from_afar(in.position, -flat, direction, direction, 0.5, sky_air);
    }

    var kept = vec3f(1.0);
    var own = max(made.glow, vec3f(0.0)) * opacity;
    if made.is_flat {
        own += surface.color * opacity;
        if !made.adds {
            kept = (1.0 - opacity) * saturate(made.passes);
        }
    } else {
        let mirrors = max(fresnel(surface, n_v), vec3f(coat_fresnel(surface, n_v)));
        if !made.adds {
            kept = (1.0 - opacity) * (1.0 - mirrors) * saturate(made.passes);
        }
        if uses(USE_SUN) {
            let sun = frame.sun_color.rgb * sun_reaches(in.position + flat * 0.02)
                * cloud_shadow(in.position);
            own += sends(surface, frame.sun_direction.xyz, opacity) * sun;
        }
        own += lamps_on(surface, uv, opacity);
        // From all around.
        var diffuse = vec3f(0.0);
        if uses(USE_SKY) {
            diffuse = sky_irradiance(surface.normal);
        }
        if uses(USE_GI) && frame.probe_levels[0].w > 0.0 {
            let around = probe_light_at(in.position, surface.normal, surface.view, surface.normal);
            if around.ready {
                diffuse = around.diffuse;
            }
        }
        let away = reflect(direction, surface.normal);
        let roughness = outer_roughness(surface);
        var mirrored = from_afar(in.position, surface.normal, surface.view, away, roughness,
            NO_FOG);
        if roughness < 0.5 {
            let met = meet(in.position, away);
            let seen = textureSampleLevel(below, linear_sampler, met.uv, 0.0).rgb;
            mirrored = mix(mirrored, seen, met.known * saturate(5.0 - 10.0 * roughness));
        }
        let table = textureSampleLevel(
            reflection_table, linear_sampler, vec2f(n_v, surface.roughness), 0.0).xy;
        var specular = reflectance(surface) * table.x + grazing_reflectance(surface) * table.y;
        var matte = (1.0 - specular) * (1.0 - surface.metallic) * surface.color / PI;
        if surface.coat > 0.0 {
            let left = 1.0 - coat_fresnel(surface, n_v);
            let coat = textureSampleLevel(
                reflection_table, linear_sampler, vec2f(n_v, surface.coat_roughness), 0.0).xy;
            matte *= left;
            specular = specular * left + surface.coat * (0.04 * coat.x + coat.y);
        }
        own += (matte * diffuse * opacity + specular * mirrored) * (1.0 - surface.occluded);
    }
    // What is behind has its fog already.
    let air = fog_before(uv, direction, distance);
    own *= air.a;
    if !made.adds {
        own += air.rgb * (1.0 - kept);
    }
    var out: FragmentOutput;
    out.light = vec4f(behind * kept + own, 1.0);
    out.motion = motion_of(in);
    return out;
}
