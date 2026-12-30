// Draws how far things are from the sun.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> visible: array<u32>;
@group(0) @binding(3) var<uniform> view: View;
// Only for things with parts cut out.
@group(0) @binding(4) var<storage, read> materials: array<Material>;
@group(0) @binding(5) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(6) var colors: texture_2d_array<f32>;
@group(0) @binding(7) var image_sampler: sampler;

@vertex
fn vs_main(
    @location(0) position: vec3f,
    @builtin(instance_index) instance: u32,
) -> @builtin(position) vec4f {
    return from_sun(position, instance);
}

fn from_sun(position: vec3f, instance: u32) -> vec4f {
    let world = transform_point(objects[visible[instance]].model, position);
    return view.view_projection * vec4f(world, 1.0);
}

struct CutoutVertex {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) material: u32,
}

@vertex
fn vs_cutout(
    @location(0) position: vec3f,
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> CutoutVertex {
    var out: CutoutVertex;
    out.clip_position = from_sun(position, instance);
    out.uv = uvs[vertex];
    out.material = objects[visible[instance]].material;
    return out;
}

@fragment
fn fs_cutout(in: CutoutVertex) {
    let material = materials[in.material];
    let image = max(material.images.x & 0xffffu, 1u) - 1u;
    if textureSample(colors, image_sampler, in.uv, image).a < cutoff(material) {
        discard;
    }
}
