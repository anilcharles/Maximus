// Lists the tiles that the pixels of a picture ask for, with one bit for each.

@group(0) @binding(1) var wanted: texture_2d<u32>;
@group(0) @binding(2) var<storage, read_write> asked: array<atomic<u32>>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(wanted)) {
        return;
    }
    let tile = textureLoad(wanted, id.xy, 0).x;
    if tile == 0u {
        return;
    }
    let bit = 1u << (tile % 32u);
    // Neighbours mostly ask for the same tile, and looking is faster than changing.
    if (atomicLoad(&asked[tile / 32u]) & bit) == 0u {
        atomicOr(&asked[tile / 32u], bit);
    }
}
