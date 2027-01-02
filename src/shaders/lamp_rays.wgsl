//#use rays
// Many Lights: how much of the lamps' light reaches each pixel, with a single ray for each, however
// many lamps there are. A pixel picks one lamp, more likely one that lights it more, and looks if
// anything is in the way.
//
// The light without shadows is known exactly. So the only thing to find out is which part of it
// arrives: on average, exactly the part that the rays find. From "Combining Analytic Direct
// Illumination and Stochastic Shadows" (Heitz et al., 2018).
//
// Where very many overlap (`frame.lens.w`), even adding them up takes long. Then a pixel only looks at
// those that rays reached close by in the previous frame, and at a few that lamp_choices.wgsl chose for
// its block of the view. Most rays go to the first ones, the rest notices new ones, and the light itself
// is what they find. From "MegaLights: Stochastic Direct Lighting" (Narkowicz and Costa, 2025).

@group(0) @binding(8) var color_texture: texture_2d<f32>;
@group(0) @binding(9) var normal_texture: texture_2d<f32>;
@group(0) @binding(10) var depth_texture: texture_depth_2d;
@group(0) @binding(11) var<storage, read> clusters: array<u32>;
// rgb: the part of each color that arrives, or the light itself without the color of the surface. a: -1
// if no lamp shines here.
@group(0) @binding(12) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var<uniform> views: array<View, VIEWS>;
// See `pack_traits`. Or a single pixel.
@group(0) @binding(14) var traits_texture: texture_2d<u32>;
// The lamps that rays reached in each tile of the previous frame, plus 1. See lamp_lists.wgsl.
@group(0) @binding(15) var<storage, read> known_lamps: array<u32>;
@group(0) @binding(16) var motion_texture: texture_2d<f32>;
// The lamp that this pixel's ray reached, plus 1, or 0.
@group(0) @binding(17) var reached: texture_storage_2d<r32uint, write>;
// What `output` has to be multiplied with, once it is smooth: the light without shadows, or the color of
// the surface.
@group(0) @binding(19) var whole: texture_storage_2d<rgba16float, write>;
// See lamp_choices.wgsl.
@group(0) @binding(18) var<storage, read> choices: array<vec2u>;

// How many of the lamps that were chosen for its block a pixel looks at.
const LOOKS = 8u;
// How many of the rays go to lamps that aren't known to reach this place, at most.
const CURIOUS = 0.4;

fn lamp_light(surface: Surface, index: u32) -> vec3f {
    let sent = lit_by(surface, lights[index]);
    return sent.matte + sent.glossy;
}

// The lamps known to reach this tile.
var<private> known: array<u32, LAMPS_PER_TILE>;
var<private> known_count: u32;

fn find_known(pixel: vec2u, uv: vec2f) {
    known_count = 0u;
    if frame.has_history == 0u {
        return;
    }
    // Where this was, and a little beside it, so that the edges of tiles don't show.
    let motion = textureLoad(motion_texture, pixel, 0).xy;
    let place = vec2i(floor((uv - motion) * frame.size.xy + (random2() - 0.5) * 8.0));
    if any(place < vec2i(0)) || any(place >= vec2i(frame.size.xy)) {
        return;
    }
    let tile = vec2u(place) / 8u;
    let first = (tile.y * lamp_tiles().x + tile.x) * LAMPS_PER_TILE;
    for (; known_count < LAMPS_PER_TILE; known_count++) {
        let lamp = known_lamps[first + known_count];
        // There can be fewer lamps than before.
        if lamp == 0u || lamp > frame.light_count {
            break;
        }
        known[known_count] = lamp - 1u;
    }
}

fn is_known(index: u32) -> bool {
    for (var i = 0u; i < known_count; i++) {
        if known[i] == index {
            return true;
        }
    }
    return false;
}

struct Chosen {
    all: vec3f,
    // Of all lamps, by how bright they are.
    sum: f32,
    index: u32,
    light: vec3f,
    brightness: f32,
}

// Keeps one of the lamps so far, more likely a brighter one. From "Weighted Random Sampling with a
// Reservoir" (Chao, 1982).
fn consider(chosen: ptr<function, Chosen>, light: vec3f, index: u32) {
    let brightness = dot(light, vec3f(0.2126, 0.7152, 0.0722));
    if brightness <= 0.0 {
        return;
    }
    (*chosen).all += light;
    (*chosen).sum += brightness;
    if random() * (*chosen).sum < brightness {
        (*chosen).index = index;
        (*chosen).light = light;
        (*chosen).brightness = brightness;
    }
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    let normal = textureLoad(normal_texture, pixel, 0);
    if depth == 0.0 || normal.w > 0.0 {
        textureStore(output, pixel, vec4f(-1.0));
        textureStore(reached, pixel, vec4u(0u));
        textureStore(whole, pixel, vec4f(0.0));
        return;
    }
    let uv = (vec2f(pixel) + 0.5) * frame.size.zw;
    let color = textureLoad(color_texture, pixel, 0);
    var surface: Surface;
    surface.position = world_position(uv, depth);
    surface.normal = decode_direction(normal.xy);
    let to_camera = frame.camera_position.xyz - surface.position;
    let distance = length(to_camera);
    surface.view = to_camera / distance;
    surface.color = color.rgb;
    surface.roughness = normal.z;
    surface.metallic = color.a;
    let leaf = unpack_leaf(normal.w);
    surface.translucent = leaf.x;
    surface.dull = leaf.y;
    if all(pixel < textureDimensions(traits_texture)) {
        surface = unpack_traits(textureLoad(traits_texture, pixel, 0).rg, surface);
    }

    seed_random(pixel, frame.number);
    let is_crowded = frame.lens.w > 0.0;
    var seen: Chosen;
    var others: Chosen;
    let tile = vec2u(uv * vec2f(CLUSTERS.xy));
    let cluster = (cluster_slice(view_distance(depth)) * CLUSTERS.y + tile.y) * CLUSTERS.x + tile.x;
    if is_crowded {
        find_known(pixel, uv);
        for (var i = 0u; i < known_count; i++) {
            consider(&seen, lamp_light(surface, known[i]), known[i]);
        }
        for (var i = 0u; i < LOOKS; i++) {
            let choice = choices[cluster * CHOICES + min(u32(random() * f32(CHOICES)), CHOICES - 1u)];
            if choice.x == 0u || is_known(choice.x - 1u) {
                continue;
            }
            let index = choice.x - 1u;
            let stands_for = bitcast<f32>(choice.y) / f32(LOOKS);
            consider(&others, lamp_light(surface, index) * stands_for, index);
        }
    } else if uses(USE_CLUSTERS) {
        let words = cluster_words();
        for (var word = 0u; word < words; word++) {
            var bits = clusters[cluster * words + word];
            while bits != 0u {
                let index = word * 32u + firstTrailingBit(bits);
                bits &= bits - 1u;
                consider(&others, lamp_light(surface, index), index);
            }
        }
    } else {
        for (var i = 0u; i < frame.light_count; i++) {
            consider(&others, lamp_light(surface, i), i);
        }
    }
    let sum = seen.sum + others.sum;
    var factor = seen.all + others.all;
    if is_crowded {
        // What is left are steps that can be seen.
        factor = (matte_color(surface) / PI + glossy_color(surface)) / frame.zenith.w;
    }
    // It has to fit in 16 bits.
    factor = clamp(factor, vec3f(1e-7), vec3f(6.0e4));
    textureStore(whole, pixel, vec4f(factor, 1.0));
    if sum <= 0.0 {
        // No lamp shines here. Where many overlap, the next frame may look at one that does.
        textureStore(output, pixel, select(vec4f(-1.0), vec4f(0.0, 0.0, 0.0, 1.0), is_crowded));
        textureStore(reached, pixel, vec4u(0u));
        return;
    }
    var chosen = seen;
    var share = 1.0;
    if others.sum > 0.0 {
        var to_others = others.sum / sum;
        // A full list leaves out lamps that reach this place too.
        if seen.sum > 0.0 && known_count < LAMPS_PER_TILE {
            to_others = min(to_others, CURIOUS);
        }
        share = 1.0 - to_others;
        if random() < to_others {
            chosen = others;
            share = to_others;
        }
    }
    share *= chosen.brightness / chosen.sum;

    let light = lights[chosen.index];
    var goal = place_on_lamp(light, surface.position, random2());
    if light.kind == SHINES_FROM_RECTANGLE && surface.translucent <= 0.0 {
        // The light is known without what is below the surface, so the ray must not look there.
        for (var i = 0u; i < 4u && dot(goal - surface.position, surface.normal) <= 0.0; i++) {
            goal = place_on_lamp(light, surface.position, random2());
        }
    }
    let to_light = goal - surface.position;
    let far = length(to_light);
    let direction = to_light / far;
    // Rays hit the most detailed meshes, but simpler ones may have been drawn. So start above the
    // surface by as much as those can be wrong, on the side of the lamp.
    var above = 0.002 + 0.001 * distance;
    if uses(USE_LOD) || uses(USE_VIRTUALIZEDGEOMETRY) {
        above += 2.0 * views[0].detail.x * distance;
    }
    // Flat pictures can be wrong by a few pixels.
    if uses(USE_IMPOSTORS) {
        above += 6.0 * views[0].detail.x * distance;
    }
    let side = select(-1.0, 1.0, dot(surface.normal, direction) > 0.0);
    let start = surface.position + surface.normal * (side * min(above, 0.25 * far));
    // From there to the lamp, or things close to the lamp would seem to be somewhere else.
    let way = goal - start;
    let length_of_way = length(way);
    var arrives = vec3f(0.0);
    var lamp = 0u;
    if !blocked(start, way / length_of_way, length_of_way) {
        lamp = chosen.index + 1u;
        arrives = chosen.light / share / factor;
        // A lamp that is seldom chosen counts a lot then. Its square still has to fit in 16 bits.
        arrives = min(arrives, vec3f(100.0));
    }
    textureStore(output, pixel, vec4f(arrives, 1.0));
    textureStore(reached, pixel, vec4u(lamp));
}
