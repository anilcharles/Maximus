// What the code of material graphs uses. Comes after common.wgsl, in the shaders that have
// `parameters`, `colors`, `values` and `image_sampler`. materials.rs adds the graphs themselves.
// Displacement needs the same formulas on the processor: change material_values.rs too.

// How large a pixel is when an image is read. What the camera sees sets it to `frame.wind.w`.
var<private> image_pixel: f32 = 1.0;

// Reads an image, as a color or as plain numbers. `image` counts from 0. virtual_textures.rs makes a
// version that reads tiles.
fn read_image(is_color: bool, image: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f) -> vec4f {
    //#virtual if uses(USE_VIRTUALTEXTURING) { return read_virtual(is_color, image, uv, uv_x * image_pixel, uv_y * image_pixel); }
    if is_color {
        return textureSampleGrad(colors, image_sampler, uv, image, uv_x * image_pixel, uv_y * image_pixel);
    }
    return textureSampleGrad(values, image_sampler, uv, image, uv_x * image_pixel, uv_y * image_pixel);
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
    // How much `uv` changes for each meter in every direction. Only for the direction of the surface.
    lies: mat2x3f,
    // The transform of the object, and a random number for it.
    model: array<vec4f, 3>,
    random: f32,
    // 1 on the front and -1 on the back.
    front: f32,
    // How far away what is behind a see-through surface is, and its color. Very far if that isn't known.
    behind: f32,
    color_behind: vec3f,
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
    // Only with `hair` do these two count.
    hair: bool,
    scatter: f32,
    backlit: f32,
}

const FAR_BEHIND = 1e5;

fn graph_lies(normal: vec3f, place: Place) -> mat2x3f {
    let lies = image_lies(normal, place);
    let size = max(abs(dot(cross(place.x, place.y), normal)), 1e-20);
    return mat2x3f(lies[0] / size, lies[1] / size);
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
        if HAS_HAIR && made.hair {
            surface.hair = true;
            // Strands run from the top of the image to its bottom.
            let strands = image_lies(plain.normal, place)[1];
            let length = length(strands);
            surface.along = select(basis(plain.normal)[1], strands / max(length, 1e-10), length > 1e-10);
            surface.stretch = 0.0;
            surface.metallic = 0.0;
            surface.messy = saturate(made.scatter);
            surface.backlit = saturate(made.backlit);
        }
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

fn graph_before_x(place: GraphPlace) -> GraphPlace {
    var p = place;
    p.uv -= p.uv_x;
    p.position -= p.x;
    return p;
}

fn graph_before_y(place: GraphPlace) -> GraphPlace {
    var p = place;
    p.uv -= p.uv_y;
    p.position -= p.y;
    return p;
}

// How far a place on an image moves within a pixel. Where it jumps back to the start, only one of both
// sides is that far away.
fn graph_shorter(after: vec2f, before: vec2f) -> vec2f {
    return select(before, after, dot(after, after) < dot(before, before));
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

// Three random numbers from 0 to 1, if this pixel should show only one of the images that fade into each
// other, by chance. Several frames then have to be averaged. Below 0 to show all of them.
var<private> graph_dice: vec3f = vec3f(-1.0);

// Random numbers for `graph_dice` that are spread evenly over neighbouring pixels and over frames.
fn graph_dice_at(pixel: vec2f) -> vec3f {
    let even = fract(52.9829189 * fract(dot(floor(pixel), vec2f(0.06711056, 0.00583715))));
    let turn = f32(frame.number % 64u) * vec3f(0.8191725, 0.6710436, 0.5497005);
    return fract(vec3f(even, even * 7.0 + 0.37, even * 13.0 + 0.71) + turn);
}

// Only one of three parts, chosen with their weights as the odds. All of them without dice.
fn graph_pick(weights: vec3f, dice: f32) -> vec3f {
    if dice < 0.0 {
        return weights;
    }
    if dice < weights.x {
        return vec3f(1.0, 0.0, 0.0);
    }
    // Rounding must not choose a part that isn't there.
    if dice < weights.x + weights.y || weights.z <= 0.0 {
        return select(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), weights.y > 0.0);
    }
    return vec3f(0.0, 0.0, 1.0);
}

// Reads one side of `graph_world_image`. With `varies`, the surface is divided into hexagons, each of
// which shows another part of the image, and they fade into each other. After "Practical Real-Time
// Hex-Tiling" (Mikkelsen, 2022), without turning the image.
fn graph_side(
    reading: u32, image: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f, varies: bool,
) -> vec4f {
    // Where the image is only a few pixels wide, nobody can see that it repeats.
    if !varies || min(dot(uv_x, uv_x), dot(uv_y, uv_y)) > 0.0625 {
        return graph_image(reading, image, uv, uv_x, uv_y);
    }
    // The three nearest middles of hexagons, and how close each is.
    let place = uv * 1.7;
    let leaning = vec2f(place.x - place.y * 0.57735027, place.y * 1.1547005);
    let first = floor(leaning);
    let inside = leaning - first;
    let last = 1.0 - inside.x - inside.y;
    let turned = last <= 0.0;
    let near = abs(vec3f(last, select(inside, 1.0 - inside.yx, turned)));
    let start = vec2i(first);
    var corners = array(start, start + vec2i(1, 0), start + vec2i(0, 1));
    if turned {
        corners[0] = start + vec2i(1, 1);
    }
    // Most places show only one of them, so that nothing gets blurred.
    var weights = pow(near, vec3f(7.0));
    weights /= weights.x + weights.y + weights.z;
    weights = max(weights - 0.04, vec3f(0.0));
    weights /= weights.x + weights.y + weights.z;
    var sum = vec4f(0.0);
    for (var i = 0; i < 3; i++) {
        if weights[i] > 0.0 {
            let corner = vec3i(corners[i], 0);
            let moved = vec2f(graph_corner(corner), graph_corner(corner + vec3i(0, 0, 7)));
            sum += weights[i] * graph_image(reading, image, uv + moved, uv_x, uv_y);
        }
    }
    return sum;
}

// `graph_growing_image` with only one of the images that fade into each other. Neighbouring pixels choose
// different ones, and a graphics card takes the time of every branch that one of them takes. So there
// is only one place that reads, and all pixels get there the same way.
fn graph_chosen_image(
    reading: u32, image: u32, position: vec3f, size: f32, grows_from: f32, varies: bool,
    p: GraphPlace,
) -> vec4f {
    let far = distance(p.position, frame.camera_position.xyz);
    let grown = clamp(0.5 * log2(max(far / max(grows_from, 0.001), 1.0)), 0.0, GROWS);
    let step = select(0.0, grown, grows_from > 0.0);
    let now = floor(step);
    let larger = select(0.0, 1.0, graph_dice.z < smoothstep(0.5, 1.0, step - now));
    let scale = exp2(-2.0 * (now + larger)) / max(size, 0.001);

    var sides = pow(abs(p.normal), vec3f(6.0));
    sides = max(sides / (sides.x + sides.y + sides.z) - 0.03, vec3f(0.0));
    let side = graph_pick(sides / (sides.x + sides.y + sides.z), graph_dice.y);
    let way = select(vec3f(-1.0), vec3f(1.0), p.normal >= vec3f(0.0));
    // The directions in the scene that go right and down on the image.
    let right = vec3f(side.y + side.z * way.z, 0.0, -side.x * way.x);
    let down = vec3f(0.0, side.y - 1.0, side.y);
    let sizes = mat2x2f(
        scale * vec2f(dot(p.x, right), dot(p.x, down)),
        scale * vec2f(dot(p.y, right), dot(p.y, down)));
    var uv = scale * vec2f(dot(position, right), dot(position, down));
    if varies {
        // See `graph_side`.
        let place = uv * 1.7;
        let leaning = vec2f(place.x - place.y * 0.57735027, place.y * 1.1547005);
        let first = floor(leaning);
        let inside = leaning - first;
        let last = 1.0 - inside.x - inside.y;
        let turned = last <= 0.0;
        var parts = pow(abs(vec3f(last, select(inside, 1.0 - inside.yx, turned))), vec3f(7.0));
        parts = max(parts / (parts.x + parts.y + parts.z) - 0.04, vec3f(0.0));
        let part = graph_pick(parts / (parts.x + parts.y + parts.z), graph_dice.x);
        let corner = vec3i(vec2i(first) + vec2i(part.yz) + select(0, i32(part.x), turned), 0);
        let moved = vec2f(graph_corner(corner), graph_corner(corner + vec3i(0, 0, 7)));
        let is_small = min(dot(sizes[0], sizes[0]), dot(sizes[1], sizes[1])) > 0.0625;
        uv += select(moved, vec2f(0.0), is_small);
    }
    let found = graph_image(reading, image, uv, sizes[0], sizes[1]);
    if reading != 2u {
        return found;
    }
    // The green of a bump points up on the image.
    return graph_bump(vec4f(found.x * right - found.y * down, found.z), found.w, p);
}

// How often an image that grows gets four times as large.
const GROWS = 3.0;

// `graph_world_image` for an image that gets larger the farther away it is, starting `grows_from` meters
// from the camera. It then stays about as large on the screen, instead of repeating very often.
fn graph_growing_image(
    reading: u32, image: u32, position: vec3f, size: f32, grows_from: f32, varies: bool,
    p: GraphPlace,
) -> vec4f {
    if graph_dice.x >= 0.0 {
        return graph_chosen_image(reading, image, position, size, grows_from, varies, p);
    }
    if grows_from <= 0.0 {
        return graph_world_image(reading, image, position, size, varies, p);
    }
    let far = distance(p.position, frame.camera_position.xyz);
    let step = clamp(0.5 * log2(max(far / grows_from, 1.0)), 0.0, GROWS);
    let now = floor(step);
    let wide = size * exp2(2.0 * now);
    // They fade into each other over about half of the way to the next size.
    let next = smoothstep(0.5, 1.0, step - now);
    let near = graph_world_image(reading, image, position, wide, varies, p);
    if next <= 0.0 {
        return near;
    }
    return mix(near, graph_world_image(reading, image, position, 4.0 * wide, varies, p), next);
}

// An image that lies on the scene from the top and the sides, `size` meters wide.
fn graph_world_image(
    reading: u32, image: u32, position: vec3f, size: f32, varies: bool, p: GraphPlace,
) -> vec4f {
    let scale = 1.0 / max(size, 0.001);
    let at = position * scale;
    let x = p.x * scale;
    let y = p.y * scale;
    if min(dot(x, x), dot(y, y)) >= 1.0 {
        // All of the image is in one pixel, so it looks the same from every side.
        let all = graph_image(reading, image, at.xz, x.xz, y.xz);
        return select(all, vec4f(0.0, 0.0, 1.0, all.w), reading == 2u);
    }
    var weights = pow(abs(p.normal), vec3f(6.0));
    weights /= weights.x + weights.y + weights.z;
    // Most places need only one side.
    weights = max(weights - 0.03, vec3f(0.0));
    weights /= weights.x + weights.y + weights.z;
    let way = select(vec3f(-1.0), vec3f(1.0), p.normal >= vec3f(0.0));
    var sum = vec4f(0.0);
    var bump = vec3f(0.0);
    // A loop, so that the code of `graph_side` is here only once. With three copies of it, and images
    // in tiles, the red of the result was always 0 on a Mac, probably by a mistake of Apple's compiler.
    for (var side = 0u; side < 3u; side++) {
        let weight = weights[side];
        if weight <= 0.0 {
            continue;
        }
        // From the top.
        var turn = vec2f(1.0);
        var uv = at.xz;
        var uv_x = x.xz;
        var uv_y = y.xz;
        if side == 0u {
            turn = vec2f(-way.x, -1.0);
            uv = at.zy;
            uv_x = x.zy;
            uv_y = y.zy;
        } else if side == 2u {
            turn = vec2f(way.z, -1.0);
            uv = at.xy;
            uv_x = x.xy;
            uv_y = y.xy;
        }
        let found = graph_side(reading, image, uv * turn, uv_x * turn, uv_y * turn, varies);
        sum += weight * found;
        if side == 0u {
            bump += weight * vec3f(0.0, found.y, -found.x * way.x);
        } else if side == 1u {
            // The green of a bump points up on the image, which is towards -z here.
            bump += weight * vec3f(found.x, 0.0, -found.y);
        } else {
            bump += weight * vec3f(found.x * way.z, found.y, 0.0);
        }
    }
    if reading != 2u {
        return sum;
    }
    return graph_bump(vec4f(bump, sum.z), sum.w, p);
}

// A bump in the scene as one on the surface. `bump.w` is how much of it goes along the surface's direction.
fn graph_bump(bump: vec4f, alpha: f32, p: GraphPlace) -> vec4f {
    // What is added to the direction of the surface, in the way that `bumpy_normal` reads it.
    let bent = normalize(p.normal * max(bump.w, 0.1) + bump.xyz - p.normal * dot(p.normal, bump.xyz));
    let lies = p.lies;
    let right = dot(lies[0], lies[0]);
    let down = dot(lies[1], lies[1]);
    if right <= 0.0 || down <= 0.0 {
        return vec4f(0.0, 0.0, 1.0, alpha);
    }
    let long = sqrt(max(right, down));
    let found = vec3f(
        dot(bent, lies[0]) * long / right, -dot(bent, lies[1]) * long / down, dot(bent, p.normal));
    return vec4f(normalize(found), alpha);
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
    return graph_seen_noise(place, levels, 0.0);
}

// How far apart the places of neighbouring pixels are, in meters, in the direction where they are closer.
fn graph_pixel_step(p: GraphPlace) -> f32 {
    return sqrt(min(dot(p.x, p.x), dot(p.y, p.y)));
}

// `graph_noise` where neighbouring pixels are `step` apart. Levels that are finer than that would only
// flicker, so their average takes their place.
fn graph_seen_noise(place: vec3f, levels: u32, step: f32) -> f32 {
    var p = place;
    var sum = 0.0;
    var size = 0.5;
    var total = 0.0;
    var wide = step;
    for (var i = 0u; i < levels; i++) {
        // From one place for every two pixels on.
        let seen = saturate(2.0 - 2.0 * wide);
        if seen <= 0.0 {
            // All finer ones are left out too.
            sum += size * 0.5;
            total += size;
            size *= 0.5;
            continue;
        }
        let corner = vec3i(floor(p));
        let f = fract(p);
        let s = f * f * (3.0 - 2.0 * f);
        // `graph_corner` of all eight corners. They share what they have in common, which is almost half.
        let c = bitcast<vec3u>(corner);
        let layers = vec2u(pcg(c.z), pcg(c.z + 1u));
        let rows = pcg_all(c.y + vec4u(0u, 1u, 0u, 1u) + layers.xxyy);
        let left = vec4f(pcg_all(c.x + rows) >> vec4u(8u));
        let right = vec4f(pcg_all(c.x + 1u + rows) >> vec4u(8u));
        let along = mix(left, right, s.x) / 16777216.0;
        let ends = mix(along.xz, along.yw, s.y);
        sum += size * mix(0.5, mix(ends.x, ends.y, s.z), seen);
        wide *= 2.0;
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

fn graph_unit(direction: vec3f) -> vec3f {
    return direction / max(length(direction), 1e-20);
}

// The ways that an image goes to the right and down.
fn graph_tangents(p: GraphPlace) -> mat2x3f {
    return mat2x3f(graph_unit(p.lies[0]), graph_unit(p.lies[1]));
}

fn graph_view_on_image(p: GraphPlace) -> vec2f {
    return p.view * graph_tangents(p);
}

fn graph_middle(p: GraphPlace) -> vec3f {
    return vec3f(p.model[0].w, p.model[1].w, p.model[2].w);
}

fn graph_scale(p: GraphPlace) -> vec3f {
    let x = vec3f(p.model[0].x, p.model[1].x, p.model[2].x);
    let y = vec3f(p.model[0].y, p.model[1].y, p.model[2].y);
    let z = vec3f(p.model[0].z, p.model[1].z, p.model[2].z);
    return vec3f(length(x), length(y), length(z));
}

fn graph_up(p: GraphPlace) -> vec3f {
    return graph_unit(vec3f(p.model[0].y, p.model[1].y, p.model[2].y));
}

// `w` is 1 for a place and 0 for a direction. The spaces are those of `SPACES` in material_graph.rs.
fn graph_to_world(v: vec3f, w: f32, space: u32, p: GraphPlace) -> vec3f {
    let whole = vec4f(v, w);
    switch space {
        case 1u: {
            return vec3f(
                dot(p.model[0], whole), dot(p.model[1], whole), dot(p.model[2], whole));
        }
        case 2u: {
            return (vec4f(v, 0.0) * frame.view).xyz + w * frame.camera_position.xyz;
        }
        case 3u: {
            let ways = graph_tangents(p);
            return ways[0] * v.x - ways[1] * v.y + p.normal * v.z;
        }
        default: {
            return v;
        }
    }
}

fn graph_from_world(v: vec3f, w: f32, space: u32, p: GraphPlace) -> vec3f {
    switch space {
        case 1u: {
            let x = p.model[0].xyz;
            let y = p.model[1].xyz;
            let z = p.model[2].xyz;
            let away = v - w * graph_middle(p);
            let size = dot(x, cross(y, z));
            return (cross(y, z) * away.x + cross(z, x) * away.y + cross(x, y) * away.z)
                / select(size, 1e-20, abs(size) < 1e-20);
        }
        case 2u: {
            return (frame.view * vec4f(v - w * frame.camera_position.xyz, 0.0)).xyz;
        }
        case 3u: {
            let ways = graph_tangents(p);
            return vec3f(dot(v, ways[0]), -dot(v, ways[1]), dot(v, p.normal));
        }
        default: {
            return v;
        }
    }
}

fn graph_screen(p: GraphPlace) -> vec2f {
    let clip = frame.view_projection * vec4f(p.position, 1.0);
    return clip.xy / max(clip.w, 1e-6) * vec2f(0.5, -0.5) + 0.5;
}

fn graph_depth(p: GraphPlace) -> f32 {
    return (frame.view_projection * vec4f(p.position, 1.0)).w;
}

fn graph_flipbook(uv: vec2f, phase: f32, sheet: vec2f) -> vec2f {
    let size = max(round(sheet), vec2f(1.0));
    // A little more, because a phase such as 0.3 is never exact.
    let number = floor(fract(phase) * size.x * size.y + 1e-3);
    let row = floor(number / size.x);
    return (fract(uv) + vec2f(number - row * size.x, row)) / size;
}

// Goes from 0 to 1 within a pixel, in which `over` changes by `change`.
fn graph_soft_step(over: f32, change: f32) -> f32 {
    return saturate(over / max(change, 1e-6) + 0.5);
}

// The modes are those of `BLENDS` in material_graph.rs.
fn graph_blend(mode: u32, a: vec3f, b: vec3f) -> vec3f {
    let one = vec3f(1.0);
    let screen = one - (one - a) * (one - b);
    switch mode {
        case 0u: { return saturate(one - (one - a) / max(b, vec3f(1e-4))); }
        case 1u: { return saturate(a / max(one - b, vec3f(1e-4))); }
        case 2u: { return min(a, b); }
        case 3u: { return abs(a - b); }
        case 4u: { return a + b - 2.0 * a * b; }
        case 5u: { return select(2.0 * screen - one, 2.0 * a * b, b < vec3f(0.5)); }
        case 6u: { return max(a, b); }
        case 7u: { return max(a + b - one, vec3f(0.0)); }
        case 8u: { return a + b; }
        case 9u: { return max(a + 2.0 * b - one, vec3f(0.0)); }
        case 10u: { return select(2.0 * screen - one, 2.0 * a * b, a < vec3f(0.5)); }
        case 11u: {
            return select(max(a, 2.0 * b - one), min(a, 2.0 * b), b < vec3f(0.5));
        }
        case 12u: { return screen; }
        default: {
            let dark = 2.0 * a * b + a * a * (one - 2.0 * b);
            let bright = sqrt(max(a, vec3f(0.0))) * (2.0 * b - one) + 2.0 * a * (one - b);
            return select(bright, dark, b < vec3f(0.5));
        }
    }
}

// The color and strength of what glows at a temperature, after Krystek, "An algorithm to calculate
// correlated colour temperature" (1985). As strong as white at 2500 kelvins.
fn graph_black_body(temperature: f32) -> vec3f {
    let t = clamp(temperature, 0.0, 15000.0);
    let u = (0.860117757 + 1.54118254e-4 * t + 1.28641212e-7 * t * t)
        / (1.0 + 8.42420235e-4 * t + 7.08145163e-7 * t * t);
    let v = (0.317398726 + 4.22806245e-5 * t + 4.20481691e-8 * t * t)
        / (1.0 - 2.89741816e-5 * t + 1.61456053e-7 * t * t);
    let x = 3.0 * u / (2.0 * u - 8.0 * v + 4.0);
    let y = 2.0 * v / (2.0 * u - 8.0 * v + 4.0);
    let c = vec3f(x / y, 1.0, (1.0 - x - y) / y);
    let color = vec3f(
        dot(c, vec3f(3.2404542, -1.5371385, -0.4985314)),
        dot(c, vec3f(-0.969266, 1.8760108, 0.041556)),
        dot(c, vec3f(0.0556434, -0.2040259, 1.0572252)));
    return max(color, vec3f(0.0)) * pow(0.0004 * t, 4.0);
}

fn graph_fuzzy(
    color: vec3f, normal: vec3f, view: vec3f, dark: f32, power: f32, bright: f32,
) -> vec3f {
    let middle = saturate(dot(graph_unit(normal), view));
    return color * (1.0 - dark * middle + bright * pow(1.0 - middle, max(power, 0.001)));
}

// Turns a place around a line through `pivot`.
fn graph_turned_about(position: vec3f, axis: vec3f, pivot: vec3f, degrees: f32) -> vec3f {
    let angle = degrees * (PI / 180.0);
    let way = graph_unit(axis);
    let away = position - pivot;
    return pivot + away * cos(angle) + cross(way, away) * sin(angle)
        + way * dot(way, away) * (1.0 - cos(angle));
}

// After "Blending in Detail" (Barré-Brisebois and Hill, 2012).
fn graph_laid_on(base: vec3f, detail: vec3f) -> vec3f {
    let t = vec3f(base.xy, max(base.z, 0.0) + 1.0);
    let u = detail * vec3f(-1.0, -1.0, 1.0);
    return normalize(t * dot(t, u) / t.z - u);
}

fn graph_whole_normal(xy: vec2f) -> vec3f {
    return vec3f(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}

// About as far as from a pixel to the next, in meters. Far from the middle of the world, places aren't
// exact enough for very small steps.
fn graph_step(p: GraphPlace) -> f32 {
    let away = length(p.position - frame.camera_position.xyz);
    let least = 1e-5 + 3e-5 * length(p.position);
    return max(away * 2.0 * frame.slopes.y * frame.size.w, least);
}

// The place of a point a step to the right (0) or down (1) on the image.
fn graph_moved(place: GraphPlace, side: u32) -> GraphPlace {
    var p = place;
    let ways = graph_tangents(p);
    let along = select(ways[0], ways[1], side == 1u) * graph_step(p);
    p.uv += along * p.lies;
    p.position += along;
    return p;
}

// The bump of a height that is known for `graph_moved` too. `depth` is how many meters 1 is.
fn graph_slope(here: f32, right: f32, down: f32, depth: f32, p: GraphPlace) -> vec3f {
    let sizes = vec2f(length(p.lies[0]), length(p.lies[1]));
    if min(sizes.x, sizes.y) <= 0.0 {
        return vec3f(0.0, 0.0, 1.0);
    }
    let rise = vec2f(here - right, down - here) * depth / graph_step(p);
    // In the way that `bumpy_normal` reads it.
    return normalize(vec3f(rise * max(sizes.x, sizes.y) / sizes, 1.0));
}

// Three random numbers for each cell of a grid.
fn graph_randoms(place: vec3f) -> vec3f {
    let cell = vec3i(floor(place));
    return vec3f(graph_corner(cell), graph_corner(cell + vec3i(131, 0, 0)),
        graph_corner(cell + vec3i(0, 131, 0)));
}

fn graph_noises(place: vec3f) -> vec3f {
    return vec3f(graph_noise(place, 1u), graph_noise(place + 31.7, 1u), graph_noise(place + 74.3, 1u));
}

// Noise without the squares that `graph_noise` has, after "Improving Noise" (Perlin, 2002). With
// `folds`, it has sharp creases.
fn graph_gradient_noise(place: vec3f, levels: u32, folds: bool) -> f32 {
    var p = place;
    var sum = 0.0;
    var size = 0.5;
    var total = 0.0;
    for (var i = 0u; i < levels; i++) {
        let f = fract(p);
        let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        var found = 0.0;
        for (var j = 0; j < 8; j++) {
            let step = vec3f(f32(j & 1), f32((j >> 1u) & 1), f32(j >> 2u));
            let slope = graph_randoms(floor(p) + step) * 2.0 - 1.0;
            let weight = mix(1.0 - s, s, step);
            found += weight.x * weight.y * weight.z * dot(slope, f - step);
        }
        sum += size * select(found, abs(found) * 2.0 - 0.5, folds);
        total += size;
        size *= 0.5;
        p = p * 2.0 + 17.0;
    }
    return saturate(sum / total + 0.5);
}

// The shapes are those of Gradient in material_graph.rs.
fn graph_gradient(shape: u32, uv: vec2f) -> f32 {
    let away = uv - 0.5;
    switch shape {
        case 0u: { return saturate(1.0 - 2.0 * length(away)); }
        case 1u: { return saturate(1.0 - 2.0 * (abs(away.x) + abs(away.y))); }
        case 2u: { return saturate(uv.x); }
        case 3u: { return saturate(uv.y); }
        default: {
            if all(away == vec2f(0.0)) {
                return 0.5;
            }
            return atan2(away.y, away.x) / (2.0 * PI) + 0.5;
        }
    }
}
