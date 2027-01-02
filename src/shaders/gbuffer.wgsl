// Draws what each pixel shows: its color, direction, material, depth and movement.
// Lighting comes later, so it is only calculated for what can be seen.
//#use copies

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var<storage, read> visible: array<u32>;
@group(0) @binding(4) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(5) var colors: texture_2d_array<f32>;
@group(0) @binding(6) var values: texture_2d_array<f32>;
@group(0) @binding(7) var image_sampler: sampler;
// All vertices, with 6 numbers each, to find out where they were.
@group(0) @binding(9) var<storage, read> vertices: array<f32>;
@group(0) @binding(8) var<storage, read> parameters: array<vec4f>;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) normal: vec3f,
    @location(1) @interpolate(flat) material: u32,
    @location(2) now: vec3f,
    @location(3) before: vec3f,
    @location(4) uv: vec2f,
    // Not 0 to show which cluster of virtualized geometry this is.
    @location(5) @interpolate(flat) tint: u32,
    @location(6) @interpolate(flat) object: u32,
}

// Where a vertex was in the previous frame, in the space of its object.
fn position_before(object: Object, vertex: u32, position: vec3f) -> vec3f {
    if object.before == 0u {
        return position;
    }
    let at = (vertex + object.before) * 6u;
    return vec3f(vertices[at], vertices[at + 1u], vertices[at + 2u]);
}

@vertex
fn vs_main(
    @location(0) own_position: vec3f,
    @location(1) own_normal: vec3f,
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    let drawn = drawn(instance, select(0u, LATE_VIEW, (instance & IS_LATE_COPY) != 0u));
    let position = copied(own_position, drawn.copy);
    let normal = copied_normal(own_normal, drawn.copy);
    let object = &objects[drawn.object];
    let still = transform_point((*object).model, position);
    let world = swayed(*object, (*object).model, still, frame.jitter.z);
    let clip = frame.view_projection * vec4f(world, 1.0);
    let before = position_before(*object, vertex, position);
    let previous_still = transform_point((*object).previous_model, before);
    let previous_world = swayed(*object, (*object).previous_model, previous_still, frame.wind.z);
    let previous = frame.previous_view_projection * vec4f(previous_world, 1.0);
    var out: VertexOutput;
    out.clip_position = clip;
    out.normal = transform_normal((*object).model, normal);
    out.material = (*object).material;
    out.object = drawn.object;
    out.now = clip.xyw;
    out.before = previous.xyw;
    out.uv = image_place(*object, uvs[vertex], position, normal);
    return out;
}

struct FragmentOutput {
    // rgb: color, a: metallic
    @location(0) color: vec4f,
    // xy: normal, z: roughness, w: how brightly it glows, or if it doesn't, `pack_leaf`
    @location(1) normal: vec4f,
    // How far the surface moved since the previous frame, as a fraction of the picture.
    @location(2) motion: vec2f,
    // Light that it gives off, in addition to what it reflects. Only if a material does that.
    //#glow @location(3) glow: vec4f,
    // See `pack_traits`. Only if a material has some.
    //#traits @location(4) traits: vec2u,
    // The tile of an image that it asks for. Only with virtual texturing.
    //#virtual @location(5) wanted: u32,
}

// How far what is seen of soft ground is from its surface.
var<private> ground_moved: vec3f;

fn graph_place(in: VertexOutput, normal: vec3f, front: bool, place: Place) -> GraphPlace {
    let object = &objects[in.object];
    let position = world_position(in.clip_position.xy * frame.size.zw, in.clip_position.z) + ground_moved;
    return GraphPlace(
        place.uv, place.uv_x, place.uv_y, place.x, place.y, position, normal,
        normalize(frame.camera_position.xyz - position), frame.jitter.z,
        graph_lies(normal, place), (*object).model, (*object).random, select(-1.0, 1.0, front),
        FAR_BEHIND, vec3f(0.0));
}

fn draw(in: VertexOutput, front: bool, above: Place) -> FragmentOutput {
    var place = above;
    let material = materials[in.material];
    var surface: Surface;
    surface.normal = normalize(in.normal) * select(-1.0, 1.0, front);
    //#tracks let soft = objects[in.object].clear;
    //#tracks var pressed = 0.0;
    //#tracks if soft > 0.0 {
    //#tracks     let ground = world_position(in.clip_position.xy * frame.size.zw, in.clip_position.z);
    //#tracks     let view = normalize(frame.camera_position.xyz - ground);
    //#tracks     let found = pressed_ground(ground, surface.normal, view, soft);
    //#tracks     pressed = found.depth;
    //#tracks     ground_moved = found.moved;
    //#tracks     surface.normal = found.normal;
    //#tracks     place.uv += moved_on_images(place, found.moved);
    //#tracks }
    surface.color = material.color;
    surface.roughness = material.roughness;
    surface.metallic = material.metallic;
    surface.translucent = translucency(material);
    surface.dull = material.dull;
    surface.scatter = material.scatter;
    var emission = material.emission;
    var glow = vec3f(0.0);
    if material.graph != 0u {
        // Upscaling averages frames.
        if any(frame.jitter.xy != vec2f(0.0)) {
            graph_dice = graph_dice_at(in.clip_position.xy);
        }
        let made = run_graph(
            material.graph, material.parameters, graph_place(in, surface.normal, front, place));
        surface = graph_surface(surface, made, place);
        emission = select(0.0, 1.0, made.is_flat);
        glow = max(made.glow, vec3f(0.0));
    } else if any(material.images != vec2u(0u)) {
        let sizes = mat2x2f(place.uv_x, place.uv_y);
        surface = add_images(surface, material, place, sizes);
    }
    //#tracks surface.color = pressed_color(surface.color, pressed);
    if in.tint != 0u {
        let number = in.tint * 0x9e3779b9u;
        let shade = vec3u(number >> 8u, number >> 16u, number >> 24u) & vec3u(0xffu);
        surface.color = vec3f(0.1) + 0.8 * vec3f(shade) / 255.0;
        surface.metallic = 0.0;
        surface.special = false;
        surface.hair = false;
        surface.coat = 0.0;
        glow = vec3f(0.0);
        emission = 0.0;
    }
    var out: FragmentOutput;
    out.color = vec4f(surface.color, surface.metallic);
    out.normal = vec4f(encode_direction(surface.normal), outer_roughness(surface),
        select(pack_leaf(surface.translucent, surface.dull, surface.scatter), emission, emission > 0.0));
    if (objects[in.object].tiled & MOVES) != 0u && max(frame.weather.x, frame.weather.y) > 0.0 {
        // weather_draw.wgsl turns it back.
        out.normal.z = -max(out.normal.z, 0.001);
    }
    //#glow out.glow = vec4f(glow, 0.0);
    //#traits out.traits = pack_traits(surface);
    //#virtual out.wanted = wanted_tile;
    let now = in.now.xy / in.now.z - frame.jitter.xy;
    out.motion = (now - in.before.xy / in.before.z) * vec2f(0.5, -0.5);
    return out;
}

// Neighbouring pixels are compared, which only works where all of them do the same.
fn place_of(in: VertexOutput) -> Place {
    let position = world_position(in.clip_position.xy * frame.size.zw, in.clip_position.z);
    return Place(in.uv, dpdx(in.uv), dpdy(in.uv), dpdx(position), dpdy(position));
}

@fragment
fn fs_main(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    image_pixel = frame.wind.w;
    return draw(in, front, place_of(in));
}

// What is left where a material is worked out later: see apart.wgsl. Nothing else gives numbers this low.
const FIRST_NOTE = 128.0;
const OBJECTS_PER_NOTE = 2048u;

@fragment
fn fs_later(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;
    out.normal = vec4f(encode_direction(normalize(in.normal)), f32(in.object % OBJECTS_PER_NOTE),
        -FIRST_NOTE - f32(in.object / OBJECTS_PER_NOTE));
    let now = in.now.xy / in.now.z - frame.jitter.xy;
    out.motion = (now - in.before.xy / in.before.z) * vec2f(0.5, -0.5);
    return out;
}

// Apart from the others, because leaving out pixels makes everything slower to draw.
@fragment
fn fs_cutout(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    image_pixel = frame.wind.w;
    let place = place_of(in);
    let material = materials[in.material];
    if material.graph != 0u {
        let normal = normalize(in.normal) * select(-1.0, 1.0, front);
        if !graph_is_solid(
            material.graph, material.parameters, graph_place(in, normal, front, place)) {
            discard;
        }
    } else {
        let image = max(material.images.x & 0xffffu, 1u) - 1u;
        let alpha = read_image(true, image, place.uv, place.uv_x, place.uv_y).a;
        if alpha < cutoff(material) {
            discard;
        }
    }
    return draw(in, front, place);
}
