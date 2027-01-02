// Draws how far things are from the sun.
//#use copies

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> visible: array<u32>;
@group(0) @binding(3) var<uniform> view: View;
// Only for things with parts cut out.
@group(0) @binding(4) var<storage, read> materials: array<Material>;
@group(0) @binding(5) var<storage, read> uvs: array<vec2f>;
@group(0) @binding(6) var colors: texture_2d_array<f32>;
@group(0) @binding(7) var image_sampler: sampler;
@group(0) @binding(8) var values: texture_2d_array<f32>;
@group(0) @binding(9) var<storage, read> parameters: array<vec4f>;

@vertex
fn vs_main(
    @location(0) position: vec3f,
    @builtin(instance_index) instance: u32,
) -> @builtin(position) vec4f {
    let drawn = drawn(instance, u32(view.detail.z));
    return from_sun(copied(position, drawn.copy), drawn.object);
}

fn place_now(object: Object, position: vec3f) -> vec3f {
    return swayed(object, object.model, transform_point(object.model, position), frame.jitter.z);
}

fn from_sun(position: vec3f, object: u32) -> vec4f {
    let world = place_now(objects[object], position);
    return view.view_projection * vec4f(world, 1.0);
}

struct CutoutVertex {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) material: u32,
    @location(2) position: vec3f,
    @location(3) normal: vec3f,
    @location(4) @interpolate(flat) object: u32,
}

@vertex
fn vs_cutout(
    @location(0) own_position: vec3f,
    @location(1) own_normal: vec3f,
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> CutoutVertex {
    let drawn = drawn(instance, u32(view.detail.z));
    let position = copied(own_position, drawn.copy);
    let normal = copied_normal(own_normal, drawn.copy);
    var out: CutoutVertex;
    out.clip_position = from_sun(position, drawn.object);
    let object = &objects[drawn.object];
    out.uv = image_place(*object, uvs[vertex], position, normal);
    out.material = (*object).material;
    out.object = drawn.object;
    out.position = place_now(*object, position);
    out.normal = transform_normal((*object).model, normal);
    return out;
}

@fragment
fn fs_cutout(in: CutoutVertex) {
    // Neighbouring pixels are compared, which only works where all of them do the same.
    let uv_x = dpdx(in.uv);
    let uv_y = dpdy(in.uv);
    let x = dpdx(in.position);
    let y = dpdy(in.position);
    let material = materials[in.material];
    if material.graph != 0u {
        let to_camera = normalize(frame.camera_position.xyz - in.position);
        let own = normalize(in.normal);
        // The side that the camera sees, as when its picture is drawn.
        let front = select(-1.0, 1.0, dot(own, to_camera) >= 0.0);
        let normal = own * front;
        let object = &objects[in.object];
        let lies = graph_lies(normal, Place(in.uv, uv_x, uv_y, x, y));
        let place = GraphPlace(
            in.uv, uv_x, uv_y, x, y, in.position, normal, to_camera, frame.jitter.z,
            lies, (*object).model, (*object).random, front, FAR_BEHIND, vec3f(0.0));
        if !graph_is_solid(material.graph, material.parameters, place) {
            discard;
        }
        return;
    }
    let image = max(material.images.x & 0xffffu, 1u) - 1u;
    if read_image(true, image, in.uv, uv_x, uv_y).a < cutoff(material) {
        discard;
    }
}
