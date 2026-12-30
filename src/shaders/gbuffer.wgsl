// Draws what each pixel shows: its color, direction, material, depth and movement.
// Lighting comes later, so it is only calculated for what can be seen.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var<storage, read> visible: array<u32>;
@group(0) @binding(4) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(5) var colors: texture_2d_array<f32>;
@group(0) @binding(6) var values: texture_2d_array<f32>;
@group(0) @binding(7) var image_sampler: sampler;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) normal: vec3f,
    @location(1) @interpolate(flat) material: u32,
    @location(2) now: vec3f,
    @location(3) before: vec3f,
    @location(4) uv: vec2f,
}

@vertex
fn vs_main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    let object = &objects[visible[instance]];
    let world = transform_point((*object).model, position);
    let clip = frame.view_projection * vec4f(world, 1.0);
    let previous_world = transform_point((*object).previous_model, position);
    let previous = frame.previous_view_projection * vec4f(previous_world, 1.0);
    var out: VertexOutput;
    out.clip_position = clip;
    out.normal = transform_normal((*object).model, normal);
    out.material = (*object).material;
    out.now = clip.xyw;
    out.before = previous.xyw;
    out.uv = uvs[vertex];
    return out;
}

struct FragmentOutput {
    // rgb: color, a: metallic
    @location(0) color: vec4f,
    // xy: normal, z: roughness, w: how brightly it glows, or if less than 0, how much light
    // shines through it
    @location(1) normal: vec4f,
    // How far the surface moved since the previous frame, as a fraction of the picture.
    @location(2) motion: vec2f,
}

fn draw(in: VertexOutput, front: bool, place: Place) -> FragmentOutput {
    let material = materials[in.material];
    var surface: Surface;
    surface.normal = normalize(in.normal) * select(-1.0, 1.0, front);
    surface.color = material.color;
    surface.roughness = material.roughness;
    surface.metallic = material.metallic;
    if any(material.images != vec2u(0u)) {
        let sizes = mat2x2f(place.uv_x, place.uv_y);
        surface = add_images(
            surface, material, place, sizes, colors, values, image_sampler);
    }
    var out: FragmentOutput;
    out.color = vec4f(surface.color, surface.metallic);
    out.normal = vec4f(encode_direction(surface.normal), surface.roughness,
        select(-translucency(material), material.emission, material.emission > 0.0));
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
    return draw(in, front, place_of(in));
}

// Apart from the others, because leaving out pixels makes everything slower to draw.
@fragment
fn fs_cutout(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    let place = place_of(in);
    let material = materials[in.material];
    let image = max(material.images.x & 0xffffu, 1u) - 1u;
    let alpha = textureSampleGrad(colors, image_sampler, place.uv, image, place.uv_x, place.uv_y).a;
    if alpha < cutoff(material) {
        discard;
    }
    return draw(in, front, place);
}
