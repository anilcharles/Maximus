//#use clouds
//#use sun_reaches
// Fog that light shines through, and clouds. The fog around the camera is cut into cells. The first
// step finds the light that each sends to the camera, and the second adds up what is in front of each.
// After "Physically-based & Unified Volumetric Rendering in Frostbite" (Hillaire, 2015).

@group(0) @binding(1) var<uniform> views: array<View, VIEWS>;
@group(0) @binding(2) var shadow_map: texture_depth_2d_array;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;
@group(0) @binding(4) var<storage, read> lights: array<Light>;
@group(0) @binding(5) var<storage, read> clusters: array<u32>;
@group(0) @binding(6) var lamp_shadow_map: texture_depth_2d_array;
@group(0) @binding(7) var cells_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(8) var cells: texture_3d<f32>;
@group(0) @binding(9) var linear_sampler: sampler;
@group(0) @binding(10) var depth_texture: texture_depth_2d;
@group(0) @binding(11) var picture: texture_2d<f32>;
@group(0) @binding(12) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var clouds: texture_2d<f32>;
@group(0) @binding(14) var farthest_out: texture_storage_2d<r32float, write>;
@group(0) @binding(15) var farthest: texture_2d<f32>;

// Where the first cells start and the last ones end, in meters from the camera.
const NEAREST = 0.5;
const FARTHEST = 400.0;

fn cell_distance(slice: f32) -> f32 {
    return NEAREST * pow(FARTHEST / NEAREST, slice);
}

fn ray_direction(uv: vec2f) -> vec3f {
    return normalize(world_position(uv, 0.01) - frame.camera_position.xyz);
}

fn spread(c: f32, g: f32) -> f32 {
    let d = 1.0 + g * g - 2.0 * g * c;
    return (1.0 - g * g) / (4.0 * PI * d * sqrt(d));
}

fn lamp_reaches(index: u32, light: Light, position: vec3f) -> f32 {
    if !uses(USE_LAMPSHADOWS) {
        return 1.0;
    }
    for (var slot = 0u; slot < SHADOWED_LAMPS; slot++) {
        if frame.shadowed_lamps[slot] != index {
            continue;
        }
        for (var side = 0u; side < 6u; side++) {
            let part = slot * 6u + side;
            let clip = views[FIRST_LAMP_VIEW + part].view_projection * vec4f(position, 1.0);
            let place = clip.xyz / clip.w;
            if clip.w > 0.0 && all(abs(place.xy) <= vec2f(1.0)) {
                let uv = place.xy * vec2f(0.5, -0.5) + 0.5;
                return textureSampleCompareLevel(lamp_shadow_map, shadow_sampler, uv, part, place.z);
            }
        }
    }
    return 1.0;
}

// What the air shines with where only the sky lights it.
fn sky_light(direction: vec3f) -> vec3f {
    if !uses(USE_SKY) {
        return vec3f(0.0);
    }
    if frame.map.x > 0.0 && frame.map.w > 0.0 {
        return panorama(normalize(vec3f(direction.x, 0.05, direction.z)), 6.0);
    }
    return sky_colors(vec3f(direction.x, max(direction.y, 0.0) * 0.3, direction.z));
}

fn lamps_light(uv: vec2f, position: vec3f, direction: vec3f, distance: f32) -> vec3f {
    var sum = vec3f(0.0);
    let ahead = frame.camera_position.xyz + direction * distance;
    let forward = -(frame.view * vec4f(ahead, 1.0)).z;
    let tile = vec2u(uv * vec2f(CLUSTERS.xy));
    let cluster = (cluster_slice(forward) * CLUSTERS.y + tile.y) * CLUSTERS.x + tile.x;
    let words = cluster_words();
    for (var word = 0u; word < words; word++) {
        var bits = clusters[cluster * words + word];
        if !uses(USE_CLUSTERS) {
            bits = select(~0u, (1u << (frame.light_count % 32u)) - 1u,
                word + 1u == words && (frame.light_count % 32u != 0u || frame.light_count == 0u));
        }
        while bits != 0u {
            let index = word * 32u + firstTrailingBit(bits);
            bits &= bits - 1u;
            let light = lights[index];
            let away = distance_to(light.position, position);
            if away < light.range {
                // Close to a lamp, a cell is larger than the bright place around it.
                let nearest = max(away, distance * 0.02);
                sum += lamp_in_air(light, position, nearest)
                    * lamp_reaches(index, light, position) / (4.0 * PI);
            }
        }
    }
    return sum;
}

fn distance_to(a: vec3f, b: vec3f) -> f32 {
    return length(a - b);
}

// How far away the last thing is that is drawn in front of each column of cells.
@compute @workgroup_size(8, 8)
fn find_farthest(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(farthest_out);
    if any(id.xy >= size) {
        return;
    }
    let whole = min(vec2u(frame.size.xy), textureDimensions(depth_texture));
    let first = id.xy * whole / size;
    let end = min(((id.xy + 1u) * whole + size - 1u) / size, whole);
    var least = 1.0;
    for (var y = first.y; y < end.y && least > 0.0; y++) {
        for (var x = first.x; x < end.x; x++) {
            least = min(least, textureLoad(depth_texture, vec2u(x, y), 0));
        }
    }
    var distance = 2.0 * FARTHEST;
    if least > 0.0 {
        distance = 0.0;
        for (var i = 0u; i < 4u; i++) {
            let uv = vec2f(id.xy + vec2u(i & 1u, i >> 1u)) / vec2f(size);
            let place = world_position(uv, least);
            distance = max(distance, length(place - frame.camera_position.xyz));
        }
    }
    textureStore(farthest_out, id.xy, vec4f(distance));
}

// Whether a cell, or one beside it that is mixed with it, is before something that is drawn.
fn is_seen(id: vec3u) -> bool {
    let last = vec2i(textureDimensions(farthest)) - 1;
    var distance = 0.0;
    for (var i = 0; i < 9; i++) {
        let column = clamp(vec2i(id.xy) + vec2i(i % 3, i / 3) - 1, vec2i(0), last);
        distance = max(distance, textureLoad(farthest, column, 0).x);
    }
    let slices = f32(textureDimensions(cells_out).z);
    return cell_distance((f32(id.z) - 1.0) / slices) <= distance;
}

const SAMPLES = 4u;

@compute @workgroup_size(4, 4, 4)
fn light_cells(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(cells_out);
    if any(id >= size) {
        return;
    }
    let from_camera = frame.camera_position.xyz;
    let middle = (vec2f(id.xy) + 0.5) / vec2f(size.xy);
    var light = vec3f(0.0);
    var density = 0.0;
    var turn = 0.0;
    if uses(USE_UPSCALING) {
        turn = f32(frame.number % 16u) * 0.618;
    }
    // Neighbours look at other distances, which hides the steps between cells.
    let start = fract(52.9829189 * fract(dot(vec2f(id.xy), vec2f(0.06711056, 0.00583715))) + turn);
    // Finding the light of the sun and of many lamps takes long.
    let is_seen = is_seen(id);
    var sun = frame.sun_color.rgb;
    if is_seen && uses(USE_SUN) && has_clouds() {
        let far = cell_distance((f32(id.z) + 0.5) / f32(size.z));
        sun *= cloud_shadow(from_camera + ray_direction(middle) * far);
    }
    for (var i = 0u; i < SAMPLES; i++) {
        let corner = vec2f(f32(i & 1u), f32(i >> 1u)) * 0.5 - 0.25;
        let uv = middle + corner / vec2f(size.xy);
        let direction = ray_direction(uv);
        let along = (f32(id.z) + (f32(i) + start) / f32(SAMPLES)) / f32(size.z);
        let distance = cell_distance(along);
        let position = from_camera + direction * distance;
        let thick = fog_density(position.y);
        var here = sky_light(direction);
        if is_seen && uses(USE_SUN) {
            here += sun * sun_reaches(position, 0.0)
                * spread(dot(direction, frame.sun_direction.xyz), 0.6);
        }
        // Each lamp takes as long as the sun, so they get half of the samples: two opposite corners.
        if is_seen && uses(USE_LIGHTS) && (i == 0u || i == 3u) {
            here += 2.0 * lamps_light(uv, position, direction, distance);
        }
        light += here * thick;
        density += thick;
    }
    textureStore(cells_out, id, vec4f(light, density) / f32(SAMPLES));
}

@compute @workgroup_size(8, 8)
fn add_up(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(cells_out);
    if any(id.xy >= size.xy) {
        return;
    }
    var light = vec3f(0.0);
    var visible = 1.0;
    var before = 0.0;
    for (var slice = 0u; slice < size.z; slice++) {
        let cell = textureLoad(cells, vec3u(id.xy, slice), 0);
        let end = cell_distance(f32(slice + 1u) / f32(size.z));
        let through = exp(-cell.a * (end - before));
        // All light of the cell, less what the cell itself takes away again.
        light += visible * cell.rgb * ((1.0 - through) / max(cell.a, 1e-6));
        visible *= through;
        before = end;
        textureStore(cells_out, vec3u(id.xy, slice), vec4f(light, visible));
    }
}

// The fog between the camera and something: its light, and how much of what is behind is seen.
fn fog_until(uv: vec2f, distance: f32) -> vec4f {
    let size = vec3f(textureDimensions(cells));
    let slice = log(max(distance, NEAREST) / NEAREST) / log(FARTHEST / NEAREST);
    // Each cell knows about the way to its far end.
    let place = min(slice, 1.0) - 0.5 / size.z;
    let near = textureSampleLevel(cells, linear_sampler, vec3f(uv, max(place, 0.5 / size.z)), 0.0);
    let first = saturate(distance / cell_distance(1.0 / size.z));
    return mix(vec4f(0.0, 0.0, 0.0, 1.0), near, select(1.0, first, place < 0.5 / size.z));
}

@compute @workgroup_size(8, 8)
fn apply(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    var color = textureLoad(picture, pixel, 0);
    if depth == 0.0 && frame.jitter.w > 0.0 {
        textureStore(output, pixel, color);
        return;
    }
    let uv = (vec2f(pixel) + 0.5) * frame.size.zw;
    let direction = ray_direction(uv);
    var distance = 2.0 * FARTHEST;
    if depth > 0.0 {
        distance = length(world_position(uv, depth) - frame.camera_position.xyz);
        if distance > FARTHEST {
            // What is further away than the cells fades into the sky.
            let start = frame.camera_position.y + direction.y * FARTHEST;
            let end = frame.camera_position.y + direction.y * distance;
            let visible = exp(-fog_depth(start, end, distance - FARTHEST));
            color = vec4f(mix(background(direction), color.rgb, visible), color.a);
        }
    } else if has_clouds() {
        // The closest places of the smaller picture that show the sky, too.
        let size = vec2i(textureDimensions(clouds));
        let place = uv * vec2f(size) - 0.5;
        let corner = vec2i(floor(place));
        let part = place - vec2f(corner);
        var sum = vec4f(0.0);
        var weight = 0.0;
        for (var i = 0; i < 4; i++) {
            let offset = vec2i(i & 1, i >> 1u);
            let cloud = textureLoad(clouds, clamp(corner + offset, vec2i(0), size - 1), 0);
            if cloud.a >= 0.0 {
                let w = mix(1.0 - part, part, vec2f(offset));
                sum += cloud * (w.x * w.y + 1e-4);
                weight += w.x * w.y + 1e-4;
            }
        }
        if weight > 0.0 {
            let cloud = sum / weight;
            color = vec4f(color.rgb * cloud.a + cloud.rgb, color.a);
        }
    }
    let air = fog_until(uv, distance);
    textureStore(output, pixel, vec4f(color.rgb * air.a + air.rgb, color.a));
}

const CLOUD_STEPS = 40;

@compute @workgroup_size(8, 8)
fn draw_clouds(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(output);
    if any(id.xy >= size) {
        return;
    }
    let whole = vec2u(frame.size.xy);
    var is_sky = false;
    for (var i = 0u; i < 4u; i++) {
        let pixel = min(id.xy * 2u + vec2u(i & 1u, i >> 1u), whole - 1u);
        is_sky |= textureLoad(depth_texture, pixel, 0) == 0.0;
    }
    if !is_sky {
        // Nobody sees these.
        textureStore(output, id.xy, vec4f(0.0, 0.0, 0.0, -1.0));
        return;
    }
    let direction = ray_direction((vec2f(id.xy) + 0.5) / vec2f(size));
    let from_camera = frame.camera_position.xyz;
    let low = frame.air.z - from_camera.y;
    let high = low + CLOUD_THICKNESS;
    var start = 0.0;
    var end = 0.0;
    if abs(direction.y) > 0.01 {
        let ends = vec2f(low, high) / direction.y;
        start = max(min(ends.x, ends.y), 0.0);
        end = max(max(ends.x, ends.y), 0.0);
    }
    end = min(end, start + 6.0 * CLOUD_THICKNESS);
    if !has_clouds() || end <= start || start > 40000.0 {
        textureStore(output, id.xy, vec4f(0.0, 0.0, 0.0, 1.0));
        return;
    }
    var turn = 0.0;
    if uses(USE_UPSCALING) {
        turn = f32(frame.number % 16u) * 0.618;
    }
    let offset = fract(52.9829189 * fract(dot(vec2f(id.xy), vec2f(0.06711056, 0.00583715))) + turn);
    let step = (end - start) / f32(CLOUD_STEPS);
    let c = dot(direction, frame.sun_direction.xyz);
    let sun = frame.sun_color.rgb * f32(uses(USE_SUN));
    var above = vec3f(0.0);
    var below = vec3f(0.0);
    if uses(USE_SKY) {
        above = sky_irradiance(vec3f(0.0, 1.0, 0.0)) / PI;
        below = sky_irradiance(vec3f(0.0, -1.0, 0.0)) / PI;
    }
    var light = vec3f(0.0);
    var visible = 1.0;
    for (var i = 0; i < CLOUD_STEPS && visible > 0.01; i++) {
        let position = from_camera + direction * (start + step * (f32(i) + offset));
        let density = cloud_density(position, true);
        if density <= 0.0 {
            continue;
        }
        var toward_sun = 0.0;
        for (var s = 0; s < 5; s++) {
            let length = 20.0 * exp2(f32(s));
            toward_sun += cloud_density(position + frame.sun_direction.xyz * length, s < 2) * length;
        }
        let depth = toward_sun * CLOUD_EXTINCTION;
        // Light is scattered many times in a cloud. Each time it gets weaker, goes deeper, and forgets
        // its direction. From "Oz: The Great and Volumetric" (Wrenninge et al., 2013).
        var arriving = 0.0;
        var part = 1.0;
        for (var bounce = 0; bounce < 4; bounce++) {
            let straight = mix(spread(c, -0.2 * part), spread(c, 0.75 * part), 0.6);
            arriving += part * straight * exp(-depth * part);
            part *= 0.5;
        }
        // What is left after many more times comes from everywhere.
        arriving += 0.09 / (1.0 + 0.12 * depth);
        let height = saturate((position.y - frame.air.z) / CLOUD_THICKNESS);
        let around = mix(below, above, 0.35 + 0.65 * height);
        let here = sun * arriving * 1.7 + around * 0.7;
        let through = exp(-density * CLOUD_EXTINCTION * step);
        light += visible * here * (1.0 - through);
        visible *= through;
    }
    // Far away, they fade into the sky.
    let clear = saturate(exp(-start / 14000.0) * smoothstep(0.01, 0.06, abs(direction.y)));
    textureStore(output, id.xy, vec4f(light * clear, mix(1.0, visible, clear)));
}
