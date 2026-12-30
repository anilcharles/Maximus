// What the code of material graphs uses. Comes after common.wgsl, in the shaders that have
// `parameters`, `colors`, `values` and `image_sampler`. materials.rs adds the graphs themselves.

// What a graph knows about a point.
struct GraphPlace {
    uv: vec2f,
    // How far `uv` and `position` move within a pixel, to pick an image of the right size.
    uv_x: vec2f,
    uv_y: vec2f,
    x: vec3f,
    y: vec3f,
    position: vec3f,
    normal: vec3f,
    // Towards the camera.
    view: vec3f,
    time: f32,
}

struct GraphResult {
    color: vec3f,
    metallic: f32,
    roughness: f32,
    glow: vec3f,
    // Relative to the image: z is straight out of the surface.
    normal: vec3f,
    // Only the color is shown, without light.
    is_flat: bool,
}

fn graph_beside_x(place: GraphPlace) -> GraphPlace {
    var p = place;
    p.uv += p.uv_x;
    p.position += p.x;
    return p;
}

fn graph_beside_y(place: GraphPlace) -> GraphPlace {
    var p = place;
    p.uv += p.uv_y;
    p.position += p.y;
    return p;
}

// `image` counts from 1. 0 is one that can't be read.
fn graph_image(reading: u32, image: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f) -> vec4f {
    if image == 0u {
        return select(vec4f(1.0), vec4f(0.0, 0.0, 1.0, 1.0), reading == 2u);
    }
    if reading == 0u {
        return textureSampleGrad(colors, image_sampler, uv, image - 1u, uv_x, uv_y);
    }
    var found = textureSampleGrad(values, image_sampler, uv, image - 1u, uv_x, uv_y);
    if reading == 2u {
        found = vec4f(found.xyz * 2.0 - 1.0, found.w);
    }
    return found;
}

// A random number for each corner of a grid.
fn graph_corner(place: vec3i) -> f32 {
    let p = bitcast<vec3u>(place);
    return f32(pcg(p.x + pcg(p.y + pcg(p.z))) >> 8u) / 16777216.0;
}

// Value noise from 0 to 1, with `levels` of detail.
fn graph_noise(place: vec3f, levels: u32) -> f32 {
    var p = place;
    var sum = 0.0;
    var size = 0.5;
    var total = 0.0;
    for (var i = 0u; i < levels; i++) {
        let corner = vec3i(floor(p));
        let f = fract(p);
        let s = f * f * (3.0 - 2.0 * f);
        var ends: array<f32, 2>;
        for (var z = 0; z < 2; z++) {
            let near = mix(
                graph_corner(corner + vec3i(0, 0, z)), graph_corner(corner + vec3i(1, 0, z)), s.x);
            let far = mix(
                graph_corner(corner + vec3i(0, 1, z)), graph_corner(corner + vec3i(1, 1, z)), s.x);
            ends[z] = mix(near, far, s.y);
        }
        sum += size * mix(ends[0], ends[1], s.z);
        total += size;
        size *= 0.5;
        p = p * 2.0 + 17.0;
    }
    // An average is rarely near 0 or 1, so this spreads it.
    return saturate((sum / total - 0.5) * 1.8 + 0.5);
}
