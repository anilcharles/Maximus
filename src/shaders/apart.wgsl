// Works out the materials that `fs_later` in gbuffer.wgsl only left a note of. Comes after that file,
// without its motion.

// The directions of the G-buffer, with such notes.
@group(0) @binding(10) var notes: texture_2d<f32>;
@group(0) @binding(11) var depth: texture_depth_2d;

@vertex
fn vs_picture(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

// How far a flat surface at `from_camera` goes on until the next pixel, in the direction `beside`.
fn until(from_camera: vec3f, beside: vec3f, normal: vec3f) -> vec3f {
    return beside * (dot(from_camera, normal) / dot(beside, normal)) - from_camera;
}

@fragment
fn fs_apart(@builtin(position) at: vec4f) -> FragmentOutput {
    let pixel = vec2u(at.xy);
    let note = textureLoad(notes, pixel, 0);
    if note.w > 0.5 - FIRST_NOTE {
        discard;
    }
    image_pixel = frame.wind.w;
    var in: VertexOutput;
    in.clip_position = vec4f(at.xy, textureLoad(depth, pixel, 0), 1.0);
    in.normal = decode_direction(note.xy);
    in.object = u32(note.z) + (u32(-note.w) - u32(FIRST_NOTE)) * OBJECTS_PER_NOTE;
    in.material = objects[in.object].material;

    let uv = at.xy * frame.size.zw;
    let position = world_position(uv, in.clip_position.z);
    let from_camera = position - frame.camera_position.xyz;
    // Round edges can face away a little, and what is seen from the side would go on forever.
    let view = normalize(from_camera);
    let flat = normalize(in.normal - view * max(dot(in.normal, view) + 0.05, 0.0));
    // Upscaling shifts the whole picture a little, which these directions don't know of. But how they
    // change from one pixel to the next stays the same.
    let ahead = camera_direction(uv);
    let here = view * length(ahead);
    let right = camera_direction(uv + vec2f(frame.size.z, 0.0)) - ahead;
    let down = camera_direction(uv + vec2f(0.0, frame.size.w)) - ahead;
    let x = until(from_camera, here + right, flat);
    let y = until(from_camera, here + down, flat);
    // Only to have some directions on the surface: none of these materials reads where it is on an image.
    let sides = basis(in.normal);
    in.uv = vec2f(dot(position, sides[0]), dot(position, sides[1]));
    let place = Place(in.uv, vec2f(dot(x, sides[0]), dot(x, sides[1])),
        vec2f(dot(y, sides[0]), dot(y, sides[1])), x, y);
    return draw(in, true, place);
}
