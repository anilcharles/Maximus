// Draws what each pixel shows: its color, direction, material, depth and movement.
// Lighting comes later, so it is only calculated for what can be seen.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var<storage, read> visible: array<u32>;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) normal: vec3f,
    @location(1) @interpolate(flat) material: u32,
    @location(2) now: vec3f,
    @location(3) before: vec3f,
}

@vertex
fn vs_main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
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
    return out;
}

struct FragmentOutput {
    // rgb: color, a: metallic
    @location(0) color: vec4f,
    // xy: normal, z: roughness, w: emission
    @location(1) normal: vec4f,
    // How far the surface moved since the previous frame, as a fraction of the picture.
    @location(2) motion: vec2f,
}

@fragment
fn fs_main(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    let material = materials[in.material];
    let normal = normalize(in.normal) * select(-1.0, 1.0, front);
    var out: FragmentOutput;
    out.color = vec4f(material.color, material.metallic);
    out.normal = vec4f(encode_direction(normal), material.roughness, material.emission);
    let now = in.now.xy / in.now.z - frame.jitter.xy;
    out.motion = (now - in.before.xy / in.before.z) * vec2f(0.5, -0.5);
    return out;
}
