// Draws how far things are from the sun.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> visible: array<u32>;
@group(0) @binding(3) var<uniform> view: View;

@vertex
fn vs_main(
    @location(0) position: vec3f,
    @builtin(instance_index) instance: u32,
) -> @builtin(position) vec4f {
    let world = transform_point(objects[visible[instance]].model, position);
    return view.view_projection * vec4f(world, 1.0);
}
