//#use weather
//#use roofs
// Puts water and snow on everything that was drawn, before it is lit.

@group(0) @binding(1) var depths: texture_depth_2d;
// The surfaces below, because what is drawn on can't be read.
@group(0) @binding(2) var normals: texture_2d<f32>;
@group(0) @binding(3) var colors: texture_2d<f32>;
// How high the highest thing is at a place, and which place that is
@group(0) @binding(4) var<storage, read> heights: array<vec2u>;

struct Drawn {
    @location(0) color: vec4f,
    // Without the last number, which stays.
    @location(1) normal: vec4f,
}

// Three corners that the whole picture fits into.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index & 1u) * 4.0 - 1.0, f32(index & 2u) * 2.0 - 1.0, 0.0, 1.0);
}

// How much of a surface is below the sky.
fn open_to_sky(position: vec3f, normal: vec3f) -> f32 {
    if frame.weather.w == 0.0 {
        return 1.0;
    }
    for (var level = 0u; level < ROOF_LEVELS; level++) {
        let cell = roof_cell(level);
        // A wall is below its own roof, but not what is in front of it.
        let at = (position.xz + normal.xz * cell * 1.2) / cell - 0.5;
        let low = vec2i(floor(at));
        let away = abs(low - roofs.middle[level].xy);
        if max(away.x, away.y) > ROOF_SIDE / 2 - 3 {
            continue;
        }
        // On a slope, the ground next to it is higher.
        let steep = min(length(normal.xz) / max(normal.y, 0.25), 3.0);
        let height = position.y + 0.12 + cell * (0.25 + 1.5 * steep);
        let part = at - floor(at);
        var open = 0.0;
        var known = 0.0;
        for (var i = 0u; i < 4u; i++) {
            let side = vec2u(i & 1u, i >> 1u);
            let corner = low + vec2i(side);
            let found = heights[roof_slot(level, corner)];
            if found.y != roof_name(corner) {
                continue;
            }
            let share = mix(1.0 - part, part, vec2f(side));
            let weight = share.x * share.y + 1e-4;
            known += weight;
            open += weight * f32(bitcast<f32>(found.x) <= height);
        }
        if known > 0.0 {
            return open / known;
        }
    }
    return 1.0;
}

@fragment
fn fs_main(@builtin(position) at: vec4f) -> Drawn {
    let pixel = vec2u(at.xy);
    let depth = textureLoad(depths, pixel, 0);
    let known = textureLoad(normals, pixel, 0);
    // The sky, and what glows, which stays as it is.
    if depth <= 0.0 || known.w > 0.0 {
        discard;
    }
    let position = world_position(at.xy * frame.size.zw, depth);
    let normal = decode_direction(known.xy);
    let color = textureLoad(colors, pixel, 0);
    // gbuffer.wgsl says like this that it moves.
    let moves = known.z < 0.0;
    let open = open_to_sky(position, normal);
    if open <= 0.0 && !moves {
        discard;
    }
    let made = weathered(position, normal, color.rgb, abs(known.z), color.a, open, moves);
    return Drawn(vec4f(made.color, made.metallic), vec4f(encode_direction(made.normal), made.roughness, 0.0));
}
