// What the code of material graphs uses. Comes after common.wgsl, in the shaders that have
// `parameters`, `colors`, `values` and `image_sampler`. materials.rs adds the graphs themselves.
// Displacement needs the same formulas on the processor: change material_values.rs too.

// Reads an image, as a color or as plain numbers. `image` counts from 0. virtual_textures.rs makes a
// version that reads tiles.
fn read_image(is_color: bool, image: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f) -> vec4f {
    //#virtual if uses(USE_VIRTUALTEXTURING) { return read_virtual(is_color, image, uv, uv_x, uv_y); }
    if is_color {
        return textureSampleGrad(colors, image_sampler, uv, image, uv_x, uv_y);
    }
    return textureSampleGrad(values, image_sampler, uv, image, uv_x, uv_y);
}

// How rough and metallic something is, its color and its small bumps, all from its images.
// `sizes` is how far `uv` moves within a pixel, or zero for the largest images.
fn add_images(
    plain: Surface,
    material: Material,
    place: Place,
    sizes: mat2x2f,
) -> Surface {
    var surface = plain;
    let color = material.images.x & 0xffffu;
    if color != 0u {
        let found = read_image(
            true, color - 1u, place.uv, sizes[0], sizes[1]);
        surface.color *= found.rgb;
    }
    let bumps = material.images.x >> 16u;
    if bumps != 0u {
        let found = read_image(
            false, bumps - 1u, place.uv, sizes[0], sizes[1]);
        surface.normal = bumpy_normal(surface.normal, found.xy, place);
    }
    let rough = material.images.y & 0xffffu;
    if rough != 0u {
        let found = read_image(
            false, rough - 1u, place.uv, sizes[0], sizes[1]);
        surface.roughness *= found.g;
        surface.metallic *= found.b;
    }
    return surface;
}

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
    // What `image_lies` says. Only for the direction of the surface.
    lies: mat2x3f,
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
    // As much as most things is 0.5.
    specular: f32,
    // How much of what the material lets through or in there is here, and what color that light gets.
    // With fuzz, the color is that of the fuzz.
    inner: f32,
    tint: vec3f,
    // How much of the surface is there, how much stronger light bends in it than in air, and what color
    // what is behind it gets. 1 if nothing behind it is seen.
    opacity: f32,
    bends: f32,
    passes: vec3f,
    // Its light is added to what is behind it.
    adds: bool,
    two_sided: bool,
    // The rest only counts if it is `special`.
    special: bool,
    occlusion: f32,
    anisotropy: f32,
    coat: f32,
    coat_roughness: f32,
    cloth: f32,
}

// Before the inputs of the Material node are known.
fn graph_plain() -> GraphResult {
    var out: GraphResult;
    out.normal = vec3f(0.0, 0.0, 1.0);
    out.specular = 0.5;
    out.inner = 1.0;
    out.tint = vec3f(1.0);
    out.occlusion = 1.0;
    out.opacity = 1.0;
    out.bends = 1.0;
    out.passes = vec3f(1.0);
    return out;
}

// Puts what a graph says on a surface.
fn graph_surface(plain: Surface, made: GraphResult, place: Place) -> Surface {
    var surface = plain;
    surface.color = saturate(made.color);
    surface.roughness = clamp(made.roughness, 0.03, 1.0);
    surface.metallic = saturate(made.metallic);
    surface.dull = saturate(1.0 - 2.0 * made.specular);
    let inner = saturate(made.inner);
    surface.translucent *= inner;
    surface.scatter *= inner;
    let bump = normalize(vec3f(made.normal.xy, max(made.normal.z, 0.001)));
    surface.normal = bumpy_normal(plain.normal, bump.xy * 0.5 + 0.5, place);
    if made.special {
        surface.special = true;
        surface.shiny = saturate(2.0 * made.specular - 1.0);
        surface.occluded = 1.0 - saturate(made.occlusion);
        // In the steps that the G-buffer has, so that it isn't 0 in only one of both.
        surface.coat = round(saturate(made.coat) * 63.0) / 63.0;
        surface.coat_roughness = clamp(made.coat_roughness, 0.03, 1.0);
        surface.stretch = clamp(made.anisotropy, -1.0, 1.0) * 0.95;
        surface.along = image_lies(plain.normal, place)[0];
        surface.fuzz = saturate(made.cloth);
        surface.tint = saturate(made.tint);
    }
    return surface;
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
        return read_image(true, image - 1u, uv, uv_x, uv_y);
    }
    var found = read_image(false, image - 1u, uv, uv_x, uv_y);
    if reading == 2u {
        found = vec4f(found.xyz * 2.0 - 1.0, found.w);
    }
    return found;
}

// Reads one side of `graph_world_image`. With `varies`, two copies that are moved by different amounts
// from place to place are mixed, after "Texture Repetition" (Quilez, 2015).
fn graph_side(
    reading: u32, image: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f, varies: bool,
) -> vec4f {
    if !varies {
        return graph_image(reading, image, uv, uv_x, uv_y);
    }
    let part = 8.0 * graph_noise(vec3f(uv * 0.31, 0.5), 2u);
    let first = floor(part);
    let a = graph_image(reading, image, uv + sin(vec2f(3.0, 7.0) * first), uv_x, uv_y);
    let b = graph_image(reading, image, uv + sin(vec2f(3.0, 7.0) * (first + 1.0)), uv_x, uv_y);
    // Where they are alike, the change is seen least.
    let unlike = dot(a.rgb - b.rgb, vec3f(0.1));
    return mix(a, b, smoothstep(0.2, 0.8, part - first - unlike));
}

// An image that lies on the scene from the top and the sides, `size` meters wide.
fn graph_world_image(
    reading: u32, image: u32, position: vec3f, size: f32, varies: bool, p: GraphPlace,
) -> vec4f {
    let scale = 1.0 / max(size, 0.001);
    let at = position * scale;
    let x = p.x * scale;
    let y = p.y * scale;
    var weights = pow(abs(p.normal), vec3f(6.0));
    weights /= weights.x + weights.y + weights.z;
    // Most places need only one side.
    weights = max(weights - 0.03, vec3f(0.0));
    weights /= weights.x + weights.y + weights.z;
    let way = select(vec3f(-1.0), vec3f(1.0), p.normal >= vec3f(0.0));
    var sum = vec4f(0.0);
    var bump = vec3f(0.0);
    if weights.y > 0.0 {
        let found = graph_side(reading, image, at.xz, x.xz, y.xz, varies);
        sum += weights.y * found;
        // The green of a bump points up on the image, which is towards -z here.
        bump += weights.y * vec3f(found.x, 0.0, -found.y);
    }
    if weights.x > 0.0 {
        let turn = vec2f(-way.x, -1.0);
        let found = graph_side(reading, image, at.zy * turn, x.zy * turn, y.zy * turn, varies);
        sum += weights.x * found;
        bump += weights.x * vec3f(0.0, found.y, -found.x * way.x);
    }
    if weights.z > 0.0 {
        let turn = vec2f(way.z, -1.0);
        let found = graph_side(reading, image, at.xy * turn, x.xy * turn, y.xy * turn, varies);
        sum += weights.z * found;
        bump += weights.z * vec3f(found.x * way.z, found.y, 0.0);
    }
    if reading != 2u {
        return sum;
    }
    // What is added to the direction of the surface, in the way that `bumpy_normal` reads it.
    let bent = normalize(p.normal * max(sum.z, 0.1) + bump - p.normal * dot(p.normal, bump));
    let lies = p.lies;
    let right = dot(lies[0], lies[0]);
    let down = dot(lies[1], lies[1]);
    if right <= 0.0 || down <= 0.0 {
        return vec4f(0.0, 0.0, 1.0, sum.w);
    }
    let long = sqrt(max(right, down));
    let found = vec3f(
        dot(bent, lies[0]) * long / right, -dot(bent, lies[1]) * long / down, dot(bent, p.normal));
    return vec4f(normalize(found), sum.w);
}

fn graph_smooth_step(low: f32, high: f32, value: f32) -> f32 {
    let part = saturate((value - low) / max(high - low, 1e-5));
    return part * part * (3.0 - 2.0 * part);
}

// How much of B there is where each has a height, for an even `alpha`.
fn graph_height_blend(alpha: f32, a: f32, b: f32, sharpness: f32) -> f32 {
    let soft = max(1.0 - saturate(sharpness), 0.02);
    // From only A to only B, whatever the heights are.
    let over = b - a + mix(-1.0 - soft, 1.0 + soft, saturate(alpha));
    return smoothstep(-soft, soft, over);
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

// Turns a place on an image around `center`.
fn graph_turned(uv: vec2f, degrees: f32, center: vec2f) -> vec2f {
    let angle = degrees * (PI / 180.0);
    let away = uv - center;
    let turned = vec2f(
        away.x * cos(angle) - away.y * sin(angle), away.x * sin(angle) + away.y * cos(angle));
    return center + turned;
}

// Turns a color around the line from black to white. 1 is once around.
fn graph_hue(color: vec3f, shift: f32) -> vec3f {
    let gray = vec3f(0.57735027);
    let angle = shift * 2.0 * PI;
    return max(vec3f(0.0), color * cos(angle) + cross(gray, color) * sin(angle)
        + gray * dot(gray, color) * (1.0 - cos(angle)));
}

fn graph_checker(place: vec2f) -> f32 {
    let square = floor(place);
    return fract((square.x + square.y) * 0.5) * 2.0;
}

// 1 in the middle of a ball and 0 outside.
fn graph_ball(far: f32, radius: f32, hardness: f32) -> f32 {
    let size = max(radius, 1e-5);
    return 1.0 - graph_smooth_step(size * min(saturate(hardness), 0.999), size, far);
}

// x: how far the nearest point is of those that lie at random, one in each cell of a grid.
// y: a random number for that point.
// After "A Cellular Texture Basis Function" (Worley, 1996).
fn graph_cells(place: vec3f) -> vec2f {
    let corner = vec3i(floor(place));
    let inside = fract(place);
    var nearest = 1e9;
    var found = 0.0;
    for (var i = 0; i < 27; i++) {
        let step = vec3i(i % 3, (i / 3) % 3, i / 9) - 1;
        let cell = corner + step;
        let point = vec3f(
            graph_corner(cell), graph_corner(cell + vec3i(131, 0, 0)),
            graph_corner(cell + vec3i(0, 131, 0)));
        let away = vec3f(step) + point - inside;
        let far = dot(away, away);
        if far < nearest {
            nearest = far;
            found = graph_corner(cell + vec3i(0, 0, 131));
        }
    }
    return vec2f(sqrt(nearest), found);
}
