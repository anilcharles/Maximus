//#use rays
// How much of the lamps' light reaches each pixel, with a single ray for each, however many lamps
// there are.
//
// The light without shadows is known exactly. So the only thing to find out is which part of it
// arrives. A pixel picks one lamp, more likely one that lights it more, and looks if anything is in
// the way. On average that is exactly the part that arrives. From "Combining Analytic Direct
// Illumination and Stochastic Shadows" (Heitz et al., 2018).

@group(0) @binding(8) var color_texture: texture_2d<f32>;
@group(0) @binding(9) var normal_texture: texture_2d<f32>;
@group(0) @binding(10) var depth_texture: texture_depth_2d;
@group(0) @binding(11) var<storage, read> clusters: array<u32>;
// rgb: the part of each color that arrives, or -1 if no lamp shines here.
@group(0) @binding(12) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var<uniform> views: array<View, VIEWS>;
// See `pack_traits`. Or a single pixel.
@group(0) @binding(14) var traits_texture: texture_2d<u32>;

fn lamp_light(surface: Surface, index: u32) -> vec3f {
    let light = lights[index];
    let to_light = light.position - surface.position;
    let distance = length(to_light);
    if distance >= light.range {
        return vec3f(0.0);
    }
    return brdf(surface, to_light / distance) * light.color * falloff(distance, light.range);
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
fn consider(chosen: ptr<function, Chosen>, surface: Surface, index: u32) {
    let light = lamp_light(surface, index);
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
    var chosen: Chosen;
    if uses(USE_CLUSTERS) {
        let tile = vec2u(uv * vec2f(CLUSTERS.xy));
        let cluster = (cluster_slice(view_distance(depth)) * CLUSTERS.y + tile.y) * CLUSTERS.x
            + tile.x;
        let words = cluster_words();
        for (var word = 0u; word < words; word++) {
            var bits = clusters[cluster * words + word];
            while bits != 0u {
                let bit = firstTrailingBit(bits);
                bits &= bits - 1u;
                consider(&chosen, surface, word * 32u + bit);
            }
        }
    } else {
        for (var i = 0u; i < frame.light_count; i++) {
            consider(&chosen, surface, i);
        }
    }
    if chosen.brightness <= 0.0 {
        textureStore(output, pixel, vec4f(-1.0));
        return;
    }

    let to_light = lights[chosen.index].position - surface.position;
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
    let way = lights[chosen.index].position - start;
    let length_of_way = length(way);
    var arrives = vec3f(0.0);
    if !blocked(start, way / length_of_way, length_of_way) {
        let share = chosen.brightness / chosen.sum;
        arrives = chosen.light / share / max(chosen.all, vec3f(1e-9));
        // A lamp that is seldom chosen counts a lot then. Its square still has to fit in 16 bits.
        arrives = min(arrives, vec3f(100.0));
    }
    textureStore(output, pixel, vec4f(arrives, 1.0));
}
