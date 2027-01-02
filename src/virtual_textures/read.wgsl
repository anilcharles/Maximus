// Reads images that are cut into tiles, of which only some are on the graphics card. Comes after
// graph.wgsl, which calls `read_virtual`.

// Must match `Table` in virtual_textures.rs. First how much coarser everything is, in levels, how
// many tiles are next to each other in `tile_colors`, how many samples a slanted surface gets in a
// row, and 1 if `footprint` is the exact one. Then two numbers for each image: where its tiles
// start in here, and how many of its levels have tiles. Then for each tile, its place counted from
// 1, or 0 if it isn't there.
@group(0) @binding(30) var<storage, read> tiles: array<u32>;
@group(0) @binding(31) var tile_colors: texture_2d_array<f32>;
@group(0) @binding(32) var tile_values: texture_2d_array<f32>;

// Must match the constants in virtual_textures.rs.
const TILES_HEADER = 4u;
const TILE = 128.0;
const TILE_BORDER = 8.0;
const TILE_STORED = TILE + 2.0 * TILE_BORDER;
const TILES_PER_LAYER_SIDE = 28u;

// The tile that this pixel asks for: one of those that it read, or 0 for none.
var<private> wanted_tile: u32;
var<private> tiles_read: u32;

// `pcg` without its last step, `(word >> 22u) ^ word`. With that step in here, Apple's compiler made
// shaders in which the red of every color was 0, if a material reads several images. Only the upper half
// of this is random enough.
fn tile_random(value: u32) -> u32 {
    let state = value * 747796405u + 2891336453u;
    return ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
}

// Each of the tiles that a pixel reads is as likely to be the one it asks for.
fn want_tile(tile: u32, uv: vec2f) {
    tiles_read += 1u;
    let count = tile_random(frame.number * 64u + tiles_read);
    let chance = tile_random(bitcast<u32>(uv.x) + tile_random(bitcast<u32>(uv.y) + count));
    if (chance >> 16u) * tiles_read < 65536u {
        wanted_tile = tile;
    }
}

// The number of a level's tile at a place, from 0 to 1. Each level has a quarter of the tiles of the one before.
fn tile_at(first: u32, levels: u32, level: u32, place: vec2f) -> u32 {
    let side = 1u << (levels - level);
    let before = ((4u << (2u * levels)) - 4u * side * side) / 3u;
    let cell = min(vec2u(place * f32(side)), vec2u(side - 1u));
    return first + before + cell.y * side + cell.x;
}

fn read_whole(is_color: bool, image: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f) -> vec4f {
    if is_color {
        return textureSampleGrad(colors, image_sampler, uv, image, uv_x, uv_y);
    }
    return textureSampleGrad(values, image_sampler, uv, image, uv_x, uv_y);
}

// Reads one level, or the next coarser one that is there. Each tile also has its place in the level
// after it, so the sampler blends the two as in a whole image.
fn read_level(
    is_color: bool, image: u32, start: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f,
) -> vec4f {
    let first = tiles[TILES_HEADER + image * 2u];
    let levels = tiles[TILES_HEADER + image * 2u + 1u];
    let place = fract(uv);
    for (var level = start; level < levels; level++) {
        let known = tiles[tile_at(first, levels, level, place)];
        if known == 0u {
            continue;
        }
        let side = f32(1u << (levels - level));
        let inside = place * side - min(floor(place * side), vec2f(side - 1.0));
        let per_layer = TILES_PER_LAYER_SIDE * TILES_PER_LAYER_SIDE;
        let layer = (known - 1u) / per_layer;
        let index = (known - 1u) % per_layer;
        let corner = vec2f(vec2u(index % tiles[1], index / tiles[1])) * TILE_STORED;
        let size = vec2f(textureDimensions(tile_colors));
        let at = (corner + TILE_BORDER + inside * TILE) / size;
        let x = uv_x * side * TILE / size;
        let y = uv_y * side * TILE / size;
        if is_color {
            return textureSampleGrad(tile_colors, image_sampler, at, layer, x, y);
        }
        return textureSampleGrad(tile_values, image_sampler, at, layer, x, y);
    }
    return read_whole(is_color, image, uv, uv_x, uv_y);
}

// How many texels a pixel covers the long and the short way. Graphics cards choose the level by these, so
// it has to be done as the card does it. Some take the ellipse that the pixel really covers, and others
// the longer and the shorter of its two sides, which is less exact where they are not at a right angle.
fn footprint(x: vec2f, y: vec2f) -> vec2f {
    let a = length(x);
    let b = length(y);
    if tiles[3] == 0u {
        return vec2f(max(a, b), min(a, b));
    }
    let sum = a * a + b * b;
    let area = abs(x.x * y.y - x.y * y.x);
    let long = sqrt(0.5 * (sum + sqrt(max(sum * sum - 4.0 * area * area, 0.0))));
    return vec2f(long, area / max(long, 1e-9));
}

// Like `textureSampleGrad` of the whole image.
fn read_virtual(is_color: bool, image: u32, uv: vec2f, uv_x: vec2f, uv_y: vec2f) -> vec4f {
    let levels = tiles[TILES_HEADER + image * 2u + 1u];
    let size = TILE * f32(1u << levels);
    let sides = footprint(uv_x, uv_y) * size;
    let pixel = max(max(sides.y, sides.x / bitcast<f32>(tiles[2])), 1e-6);
    let level = max(log2(pixel) + bitcast<f32>(tiles[0]), 0.0);
    if level >= f32(levels) {
        return read_whole(is_color, image, uv, uv_x, uv_y);
    }
    let finer = u32(level);
    want_tile(tile_at(tiles[TILES_HEADER + image * 2u], levels, finer, fract(uv)), uv);
    return read_level(is_color, image, finer, uv, uv_x, uv_y);
}
