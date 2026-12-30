// Finds what each pixel of the visibility buffer shows, and lights it with the sun and the sky,
// without shadows. Comes after geometry.wgsl.

@group(0) @binding(11) var visibility_buffer: texture_2d<u32>;
@group(0) @binding(12) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var<uniform> params: Params;

// Where the ray through a pixel meets the triangle's plane: how close it is to the second and
// third corner, as two numbers that go from 0 to 1.
fn place_on_triangle(pixel: vec2f, corners: array<vec3f, 3>) -> vec2f {
    let eye = frame.camera_position.xyz;
    let along = world_position(pixel * frame.size.zw, 0.5) - eye;
    let ab = corners[1] - corners[0];
    let ac = corners[2] - corners[0];
    let across = cross(along, ac);
    let scale = 1.0 / dot(ab, across);
    let start = eye - corners[0];
    return vec2f(dot(start, across), dot(along, cross(start, ab))) * scale;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let middle = vec2f(pixel) + 0.5;
    let eye = frame.camera_position.xyz;
    let found = textureLoad(visibility_buffer, pixel, 0).r;
    if found == 0u {
        let direction = normalize(world_position(middle * frame.size.zw, 0.5) - eye);
        textureStore(output, pixel, vec4f(sky(direction), 1.0));
        return;
    }
    let item = visible[(found - 1u) / TRIANGLES];
    let cluster = clusters[item.cluster];
    let object = objects[item.object];
    var numbers: array<u32, 3>;
    var corners: array<vec3f, 3>;
    for (var i = 0u; i < 3u; i++) {
        numbers[i] = vertex_number(cluster, (found - 1u) % TRIANGLES, i);
        corners[i] = transform_point(object.model, vertex_position(numbers[i]));
    }
    let ab = corners[1] - corners[0];
    let ac = corners[2] - corners[0];
    let at = place_on_triangle(middle, corners);
    // The same for the pixels to the right and below, to know how large a pixel is on the images.
    let at_x = place_on_triangle(middle + vec2f(1.0, 0.0), corners) - at;
    let at_y = place_on_triangle(middle + vec2f(0.0, 1.0), corners) - at;
    let uv = uvs[numbers[0]];
    let uv_ab = uvs[numbers[1]] - uv;
    let uv_ac = uvs[numbers[2]] - uv;
    let place = Place(
        uv + uv_ab * at.x + uv_ac * at.y,
        uv_ab * at_x.x + uv_ac * at_x.y,
        uv_ab * at_y.x + uv_ac * at_y.y,
        ab * at_x.x + ac * at_x.y,
        ab * at_y.x + ac * at_y.y,
    );
    let position = corners[0] + ab * at.x + ac * at.y;
    let distance = length(eye - position);
    let view = (eye - position) / distance;

    let material = materials[object.material];
    let normal = vertex_normal(numbers[0]) * (1.0 - at.x - at.y)
        + vertex_normal(numbers[1]) * at.x + vertex_normal(numbers[2]) * at.y;
    let front = dot(cross(ab, ac), view) >= 0.0;
    var surface: Surface;
    surface.position = position;
    surface.view = view;
    surface.normal = normalize(transform_normal(object.model, normal)) * select(-1.0, 1.0, front);
    surface.color = material.color;
    surface.roughness = material.roughness;
    surface.metallic = material.metallic;
    if any(material.images != vec2u(0u)) {
        surface = add_images(surface, material, place, mat2x2f(place.uv_x, place.uv_y),
            colors, values, image_sampler);
    }
    var light = surface.color * material.emission;
    if material.emission == 0.0 {
        light = brdf(surface, frame.sun_direction.xyz) * frame.sun_color.rgb
            + sky_irradiance(surface.normal) * surface.color / PI;
        light = fog(light, -view, distance);
    }
    if params.show_clusters == 1u {
        let number = pcg(item.cluster + pcg(item.object));
        let color = vec3f(vec3u(number, number >> 8u, number >> 16u) & vec3u(255u)) / 255.0;
        light = color * (0.35 + 0.65 * abs(dot(surface.normal, view)));
    }
    textureStore(output, pixel, vec4f(light, 1.0));
}
