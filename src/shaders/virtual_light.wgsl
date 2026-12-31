// How much of the sun reaches each pixel, and which pages of the shadow map that takes.

@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var<uniform> sun: SunPages;
// For each page around the camera, its place in the atlas, counted from 1. 0 if it isn't there.
@group(0) @binding(4) var<storage, read> table: array<u32>;
// One bit for each page.
@group(0) @binding(5) var<storage, read_write> wanted: array<atomic<u32>>;
@group(0) @binding(6) var atlas: texture_depth_2d;
@group(0) @binding(7) var shadow_sampler: sampler_comparison;
@group(0) @binding(8) var output: texture_storage_2d<r32float, write>;

// The average of 9 places in an area of 3 x 3 texels.
fn page_light(slot: u32, place: vec2f, depth: f32) -> f32 {
    let size = vec2f(ATLAS_PAGES * (PAGE_INSIDE + 2u * PAGE_BORDER));
    let corner = vec2f(vec2u(slot % ATLAS_PAGES.x, slot / ATLAS_PAGES.x));
    let texels = corner * f32(PAGE_INSIDE + 2u * PAGE_BORDER) + f32(PAGE_BORDER)
        + place * f32(PAGE_INSIDE);
    var light = 0.0;
    for (var i = 0; i < 9; i++) {
        let offset = vec2f(f32(i % 3), f32(i / 3)) - 1.0;
        light += textureSampleCompareLevel(atlas, shadow_sampler, (texels + offset) / size, depth);
    }
    return light / 9.0;
}

fn sun_part(position: vec3f, normal: vec3f) -> f32 {
    let distance = length(position - frame.camera_position.xyz);
    let pixel = 2.0 * frame.slopes.y * frame.size.w * distance;
    let texel = page_size(0u) / f32(PAGE_INSIDE);
    // Texels are half as large as pixels to as large.
    let exact = i32(floor(log2(max(pixel, 1e-6) / texel) + sun.coarser));
    let slope = 1.0 - saturate(dot(normal, frame.sun_direction.xyz));
    // How far below the real surface a simpler mesh can be here, which the shadow map may show.
    var error = 0.0;
    if uses(USE_LOD) {
        error = frame.slopes.w * distance;
    }
    var is_marked = false;
    for (var level = u32(clamp(exact, 0, i32(SUN_LEVELS) - 1)); level < SUN_LEVELS; level++) {
        let size = page_size(level);
        // Look a little above the surface, or it would cast a shadow on itself.
        let above = size / f32(PAGE_INSIDE) * (1.0 + 2.0 * slope) + error;
        let on_map = on_sun_map(sun, position + normal * above);
        let place = on_map.xy / size;
        let page = vec2i(floor(place));
        let inside = page - sun.windows[level].xy;
        if any(inside < vec2i(0)) || any(inside >= vec2i(i32(SUN_WINDOW))) {
            continue;
        }
        let entry = page_entry(level, page);
        if !is_marked {
            atomicOr(&wanted[entry / 32u], 1u << (entry % 32u));
            is_marked = true;
        }
        // Until it is drawn, a coarser one has to do.
        let slot = table[entry];
        if slot != 0u {
            return page_light(slot - 1u, place - vec2f(page), on_map.z);
        }
    }
    return 1.0;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    var light = 1.0;
    if depth > 0.0 {
        let uv = (vec2f(pixel) + 0.5) * frame.size.zw;
        let normal = textureLoad(normal_texture, pixel, 0);
        let direction = decode_direction(normal.xy);
        // The sun can shine through from the other side.
        let is_behind = dot(direction, frame.sun_direction.xyz) < 0.0;
        light = sun_part(world_position(uv, depth), select(direction, -direction, is_behind));
    }
    textureStore(output, pixel, vec4f(light));
}
