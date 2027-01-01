// Remembers which lamps reach each tile of 8 x 8 pixels, for lamp_rays.wgsl in the next frame.

// The lamp that each pixel's ray reached, plus 1, or 0.
@group(0) @binding(1) var reached: texture_2d<u32>;
@group(0) @binding(2) var<storage, read_write> known_lamps: array<u32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let tiles = lamp_tiles();
    if any(id.xy >= tiles) {
        return;
    }
    var lamps: array<u32, LAMPS_PER_TILE>;
    var count = 0u;
    for (var i = 0u; i < 64u && count < LAMPS_PER_TILE; i++) {
        // Not row by row, so that a full list has lamps from everywhere in the tile.
        let place = (i * 37u) % 64u;
        let pixel = id.xy * 8u + vec2u(place % 8u, place / 8u);
        if any(pixel >= vec2u(frame.size.xy)) {
            continue;
        }
        let lamp = textureLoad(reached, pixel, 0).r;
        var is_new = lamp != 0u;
        for (var k = 0u; k < count; k++) {
            is_new = is_new && lamps[k] != lamp;
        }
        if is_new {
            lamps[count] = lamp;
            count++;
        }
    }
    let first = (id.y * tiles.x + id.x) * LAMPS_PER_TILE;
    for (var i = 0u; i < LAMPS_PER_TILE; i++) {
        known_lamps[first + i] = lamps[i];
    }
}
