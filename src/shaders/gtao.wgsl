// How much of its surroundings each point can see, from the depth of the pixels around it. For every
// second pixel in each direction, and blur.wgsl fills in the others.
//
// From "Practical Realtime Strategies for Accurate Indirect Occlusion" (Jimenez et al., 2016).
// It looks along a few lines across the picture, and finds how high the horizon is on each side.

@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var output: texture_storage_2d<r32float, write>;

const LINES = 2u;
const STEPS = 5u;
// Only things within this distance count, in meters.
const RADIUS = 1.5;
// The furthest to look across the picture, as a part of its height.
const MOST_PIXELS = 0.12;

// x: right, y: up, z: towards the camera
fn view_position(pixel: vec2i) -> vec3f {
    let inside = clamp(pixel, vec2i(0), vec2i(frame.size.xy) - 1);
    let distance = view_distance(textureLoad(depth_texture, inside, 0));
    let place = (vec2f(inside) + 0.5) * frame.size.zw * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    return vec3f(place * frame.slopes.xy * distance, -distance);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = vec2i(id.xy * 2u);
    if any(pixel >= vec2i(frame.size.xy)) {
        return;
    }
    if textureLoad(depth_texture, pixel, 0) == 0.0 {
        textureStore(output, id.xy, vec4f(1.0));
        return;
    }
    let center = view_position(pixel);
    let view = normalize(-center);
    let world_normal = decode_direction(textureLoad(normal_texture, pixel, 0).xy);
    let normal = (frame.view * vec4f(world_normal, 0.0)).xyz;

    let pixels_per_meter = frame.size.y * 0.5 / (frame.slopes.y * -center.z);
    let reach = min(RADIUS * pixels_per_meter, frame.size.y * MOST_PIXELS);
    // Different for each of 4 x 4 pixels. blur.wgsl averages them.
    let cell = id.xy % 4u;
    let turn = (f32((cell.x * 5u + cell.y * 7u) % 16u) + 0.5) / 16.0;
    let shift = f32((cell.x * 3u + cell.y * 9u + 2u) % 16u) / 16.0;

    var visible = 0.0;
    for (var line = 0u; line < LINES; line++) {
        let angle = (f32(line) + turn) * PI / f32(LINES);
        let direction = vec3f(cos(angle), sin(angle), 0.0);
        let across = direction - view * dot(direction, view);
        let axis = normalize(cross(direction, view));
        let flat_normal = normal - axis * dot(normal, axis);
        let length_n = max(length(flat_normal), 1e-4);
        let cos_n = clamp(dot(flat_normal, view) / length_n, -1.0, 1.0);
        let n = sign(dot(across, flat_normal)) * acos(cos_n);
        let sin_n = sin(n);

        var arcs = 0.0;
        for (var side = -1.0; side < 2.0; side += 2.0) {
            // Nothing below the surface can be seen anyway.
            let lowest = cos(n + side * PI * 0.5);
            var horizon = lowest;
            for (var i = 0u; i < STEPS; i++) {
                let part = (f32(i) + shift + 0.05) / f32(STEPS);
                // Look closer together near the point.
                let offset = max(part * part * reach, f32(i) + 1.0) * side;
                let there = pixel + vec2i(round(direction.xy * vec2f(offset, -offset)));
                let to_there = view_position(there) - center;
                let distance = length(to_there);
                let weight = saturate(2.0 - 2.0 * distance / RADIUS);
                let found = mix(lowest, dot(to_there, view) / max(distance, 1e-4), weight);
                // Light comes in behind thin things, such as grass: the horizon sinks again once
                // there is something lower behind them.
                horizon = select(mix(horizon, found, 0.2), found, found > horizon);
            }
            var h = side * acos(clamp(horizon, -1.0, 1.0));
            h = n + clamp(h - n, -PI * 0.5, PI * 0.5);
            arcs += (cos_n + 2.0 * h * sin_n - cos(2.0 * h - n)) * 0.25;
        }
        visible += length_n * arcs;
    }
    textureStore(output, id.xy, vec4f(saturate(visible / f32(LINES))));
}
