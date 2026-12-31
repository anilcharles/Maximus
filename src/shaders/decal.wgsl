// Puts the picture of a decal on whatever is inside its box, after everything else is drawn and
// before it is lit.

struct Decal {
    model: array<vec4f, 3>,
    inverse: array<vec4f, 3>,
    // Which way it faces.
    up: vec3f,
    material: u32,
}

@group(0) @binding(1) var<storage, read> decals: array<Decal>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var depths: texture_depth_2d;
// The surfaces below, because what is drawn on can't be read.
@group(0) @binding(4) var normals: texture_2d<f32>;
@group(0) @binding(5) var colors: texture_2d_array<f32>;
@group(0) @binding(6) var values: texture_2d_array<f32>;
@group(0) @binding(7) var image_sampler: sampler;
@group(0) @binding(8) var<storage, read> parameters: array<vec4f>;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) decal: u32,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    // Two triangles on each of three sides, and on the opposite ones.
    let axis = (vertex / 6u) % 3u;
    let is_high = vertex >= 18u;
    var corner = array(0u, 1u, 2u, 2u, 1u, 3u)[vertex % 6u];
    let rows = decals[instance].model;
    if !is_high {
        corner = (corner >> 1u) | ((corner & 1u) << 1u);
    }
    var point = vec3f(0.0);
    point[axis] = select(-0.5, 0.5, is_high);
    point[(axis + 1u) % 3u] = f32(corner & 1u) - 0.5;
    point[(axis + 2u) % 3u] = f32(corner >> 1u) - 0.5;
    var out: VertexOutput;
    out.clip_position = frame.view_projection * vec4f(transform_point(rows, point), 1.0);
    out.decal = instance;
    return out;
}

struct FragmentOutput {
    // Mixed with what is there by its alpha. The alpha there says how metallic it is, which also
    // gets less.
    @location(0) color: vec4f,
    // As in gbuffer.wgsl, but without the last number, which stays.
    @location(1) normal: vec4f,
}

// How far it is from `position` to where a neighbouring pixel sees the same flat surface.
fn beside(pixel: vec2f, position: vec3f, normal: vec3f, depth: f32) -> vec3f {
    let eye = frame.camera_position.xyz;
    let along = world_position(pixel * frame.size.zw, depth) - eye;
    let slope = dot(along, normal);
    let far = dot(position - eye, normal) / select(-1.0, 1.0, slope >= 0.0) / max(abs(slope), 1e-5);
    // Close to the horizon, the next pixel can be very far away.
    return along * clamp(far, 0.5, 2.0) + eye - position;
}

fn turned(rows: array<vec4f, 3>, direction: vec3f) -> vec3f {
    return vec3f(
        dot(rows[0].xyz, direction), dot(rows[1].xyz, direction), dot(rows[2].xyz, direction));
}

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    let pixel = vec2u(in.clip_position.xy);
    let depth = textureLoad(depths, pixel, 0);
    let known = textureLoad(normals, pixel, 0);
    // The sky, and what glows, which stays as it is.
    if depth <= 0.0 || known.w > 0.0 {
        discard;
    }
    let decal = decals[in.decal];
    let position = world_position(in.clip_position.xy * frame.size.zw, depth);
    let local = transform_point(decal.inverse, position);
    if any(abs(local) > vec3f(0.5)) {
        discard;
    }
    let normal = decode_direction(known.xy);
    // Steep sides would only have streaks.
    var alpha = smoothstep(0.1, 0.4, dot(normal, decal.up));
    alpha *= 1.0 - smoothstep(0.4, 0.5, abs(local.y));

    var place: Place;
    place.x = beside(in.clip_position.xy + vec2f(1.0, 0.0), position, normal, depth);
    place.y = beside(in.clip_position.xy + vec2f(0.0, 1.0), position, normal, depth);
    place.uv = local.xz + 0.5;
    place.uv_x = turned(decal.inverse, place.x).xz;
    place.uv_y = turned(decal.inverse, place.y).xz;

    let material = materials[decal.material];
    var surface: Surface;
    surface.normal = normal;
    surface.color = material.color;
    surface.roughness = material.roughness;
    if material.graph != 0u {
        let at = GraphPlace(
            place.uv, place.uv_x, place.uv_y, place.x, place.y, position, normal,
            normalize(frame.camera_position.xyz - position), frame.jitter.z,
            image_lies(normal, place));
        alpha *= saturate(graph_mask(material.graph, material.parameters, at));
        let made = run_graph(material.graph, material.parameters, at);
        surface.color = saturate(made.color);
        surface.roughness = clamp(made.roughness, 0.03, 1.0);
        let bump = normalize(vec3f(made.normal.xy, max(made.normal.z, 0.001)));
        surface.normal = bumpy_normal(normal, bump.xy * 0.5 + 0.5, place);
    } else {
        let sizes = mat2x2f(place.uv_x, place.uv_y);
        surface = add_images(surface, material, place, sizes);
        let image = material.images.x & 0xffffu;
        if image != 0u {
            alpha *= read_image(true, image - 1u, place.uv, place.uv_x, place.uv_y).a;
        } else {
            // A round stain.
            alpha *= 1.0 - smoothstep(0.3, 0.5, length(local.xz));
        }
    }
    if alpha < 0.004 {
        discard;
    }
    var out: FragmentOutput;
    out.color = vec4f(surface.color, alpha);
    let mixed = normalize(mix(normal, surface.normal, alpha));
    out.normal = vec4f(encode_direction(mixed), mix(known.z, surface.roughness, alpha), 0.0);
    return out;
}
