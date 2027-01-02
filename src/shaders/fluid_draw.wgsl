//#use fog_before
//#use fluid
// Draws a grid of smoke and fire on the lit picture: it goes through it step by step for each pixel.

@group(0) @binding(7) var depth_texture: texture_depth_2d;
@group(0) @binding(10) var particle_noise: texture_3d<f32>;
@group(0) @binding(11) var particle_sampler: sampler;
@group(0) @binding(15) var fog_cells: texture_3d<f32>;
@group(0) @binding(16) var linear_sampler: sampler;
@group(0) @binding(32) var matter: texture_3d<f32>;
@group(0) @binding(37) var light: texture_3d<f32>;

const MOST_STEPS = 72.0;

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4f {
    // The sides of a box that are seen from inside, so that it is there when the camera is in it.
    let side = vertex / 6u;
    let corner = array(vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0), vec2f(0.0, 1.0), vec2f(1.0, 0.0),
        vec2f(1.0, 1.0))[vertex % 6u];
    let axis = side % 3u;
    let is_far = side >= 3u;
    let two = select(corner.yx, corner, is_far);
    var place: vec3f;
    place[axis] = f32(is_far);
    place[(axis + 1u) % 3u] = two.x;
    place[(axis + 2u) % 3u] = two.y;
    return frame.view_projection * vec4f(fluid.corner + place * fluid.cells * fluid.cell, 1.0);
}

fn onward(cosine: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / pow(1.0 + g2 - 2.0 * g * cosine, 1.5);
}

@fragment
fn fs_main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let uv = pixel.xy * frame.size.zw;
    let clip = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let ahead = frame.inverse_view_projection * vec4f(clip, 0.5, 1.0);
    let camera = frame.camera_position.xyz;
    let direction = normalize(ahead.xyz / ahead.w - camera);
    let size = fluid.cells * fluid.cell;
    // Where it goes into the box and out of it
    let nearest = (fluid.corner - camera) / direction;
    let other = (fluid.corner + size - camera) / direction;
    let enters = min(nearest, other);
    let leaves = max(nearest, other);
    let start = max(max(enters.x, max(enters.y, enters.z)), 0.02);
    let forward = -vec3f(frame.view[0].z, frame.view[1].z, frame.view[2].z);
    let behind = view_distance(textureLoad(depth_texture, vec2u(pixel.xy), 0))
        / max(dot(direction, forward), 1e-3);
    let end = min(min(leaves.x, min(leaves.y, leaves.z)), behind);
    if end <= start {
        discard;
    }
    let steps = clamp(ceil((end - start) / (fluid.cell * 1.2)), 4.0, MOST_STEPS);
    let length = (end - start) / steps;
    // Each pixel starts elsewhere, or the steps would be seen as layers.
    let turn = f32(frame.number % 32u) * 5.588238;
    let random = fract(52.9829189 * fract(dot(pixel.xy + turn, vec2f(0.06711056, 0.00583715))));
    let sun = frame.sun_color.rgb * 0.5 * mix(
        onward(dot(direction, frame.sun_direction.xyz), 0.5),
        onward(dot(direction, frame.sun_direction.xyz), -0.2), 0.4);
    let brightest = max(fluid.color.r, max(fluid.color.g, max(fluid.color.b, 1e-4)));
    var seen = vec3f(0.0);
    var left = 1.0;
    var middle = 0.0;
    var weight = 0.0;
    for (var i = 0.0; i < steps && left > 0.01; i += 1.0) {
        let distance = start + (i + random) * length;
        let place = camera + direction * distance - fluid.corner;
        // It fades away before the grid ends, or it would be cut off there.
        let part_up = place / size;
        let sides = min(part_up, 1.0 - part_up);
        let fades = smoothstep(0.0, 0.25, 1.0 - part_up.y) * smoothstep(0.0, 0.1, min(sides.x, sides.z));
        let found = textureSampleLevel(matter, linear_sampler, part_up, 0.0).xy * fades;
        if found.x + found.y < 0.004 {
            continue;
        }
        // Finer wisps than the cells can hold. They go up with the rest.
        let fine = textureSampleLevel(particle_noise, particle_sampler,
            (fluid.corner + place) / (fluid.cell * 26.0)
                - vec3f(0.0, fluid.time * sqrt(fluid.reach) * 0.06 / fluid.cell, fluid.seed), 0.0).r;
        let smoke = max(found.x - (1.0 - found.x) * fine * 0.35, 0.0) * 1.15;
        let heat = fluid.is_fire * saturate(found.y * 1.35 - fine * 0.45);
        let hides = (smoke + heat * 0.5) * fluid.thickness;
        let shows = exp(-hides * length);
        let lit = textureSampleLevel(light, linear_sampler, place / size, 0.0);
        let high = saturate((place.y - fluid.source.y) / fluid.reach);
        // Soot is darker than the smoke of wet leaves.
        var color = mix(fluid.color, vec3f(0.06), fluid.is_fire);
        color = mix(color, fluid.end_color, fluid.has_end_color * smoothstep(0.1, 0.9, high));
        var light_here = color / PI * (lit.rgb + sun * lit.a) * smoke;
        if heat > 0.0 {
            // Like all that is hot, it turns from red to yellow the brighter it is.
            light_here += brightest * pow(fluid.color / brightest, vec3f(1.7 - 1.0 * heat))
                * (0.1 + 3.2 * heat * heat * heat) * heat * 3.0;
        }
        let part = left * (1.0 - shows);
        seen += part * light_here / max(smoke + heat * 0.5, 1e-4);
        middle += part * distance;
        weight += part;
        left *= shows;
    }
    if weight <= 0.0 {
        discard;
    }
    let fog = fog_before(uv, direction, middle / weight);
    let hidden = 1.0 - left;
    return vec4f(seen * fog.a + fog.rgb * hidden, hidden);
}
